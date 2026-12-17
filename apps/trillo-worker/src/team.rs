//! The team's Durable Object: one instance ("team") holds everybody's
//! accounts, the MLS key packages, the conversations, the ordered event log
//! and the encrypted files, in its own SQLite database.
//!
//! One object for a team of a few people keeps everything in a single total
//! order, which MLS needs (commits of a group must be applied in the same
//! order by everybody), and costs nothing on the free plan.
//!
//! Every SQL read-check-write below runs without an `.await` in between, so
//! the Workers runtime never interleaves two requests inside it.

mod files;
mod preview;
mod pruning;
mod push;
mod updates;
mod usage;

use sha2::{Digest, Sha256};
use trillo_protocol::Presence;
use trillo_protocol::api::*;
use worker::{
    DurableObject, Env, Method, Request, Response, Result, SqlStorage, SqlStorageValue, State,
    WebSocket, WebSocketIncomingMessage, WebSocketPair, durable_object, js_sys,
};

/// Events returned by one `GET /api/v1/events`.
const PAGE_SIZE: i64 = 500;
/// Size of one stored piece of a file (SQLite rows hold at most 2 MB).
const CHUNK: usize = 1024 * 1024;

#[durable_object]
pub struct Team {
    state: State,
    env: Env,
}

impl DurableObject for Team {
    fn new(state: State, env: Env) -> Self {
        let team = Self { state, env };
        if let Err(e) = team.migrate() {
            worker::console_error!("schema non creato: {e}");
        }
        team
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        match self.route(req).await {
            Ok(res) => Ok(res),
            Err(ApiError(status, msg)) => Response::error(msg, status),
        }
    }

    async fn websocket_message(&self, ws: WebSocket, msg: WebSocketIncomingMessage) -> Result<()> {
        // Clients only send keep-alive pings; answer so proxies keep the line open.
        if let WebSocketIncomingMessage::String(text) = msg
            && text == "ping"
        {
            ws.send_with_str("pong")?;
            // When this device last spoke: one that has gone silent gets
            // a notification instead (see `push.rs`).
            let _ = ws.serialize_attachment(now_ms() as f64);
        }
        Ok(())
    }

    async fn websocket_close(
        &self,
        _ws: WebSocket,
        _code: usize,
        _reason: String,
        _was_clean: bool,
    ) -> Result<()> {
        Ok(())
    }

    async fn websocket_error(&self, _ws: WebSocket, _error: worker::Error) -> Result<()> {
        Ok(())
    }
}

/// An HTTP status with a message in Italian for the user.
struct ApiError(u16, &'static str);

impl From<worker::Error> for ApiError {
    fn from(e: worker::Error) -> Self {
        worker::console_error!("errore interno: {e}");
        ApiError(500, "errore interno del server")
    }
}

type ApiResult<T> = std::result::Result<T, ApiError>;

/// The device making the request.
struct Caller {
    user: UserId,
    device: DeviceId,
}

/// A request to link one more device, as stored.
struct LinkRow {
    user: UserId,
    expires_at: i64,
    status: String,
    device_name: String,
    claim_hash: Vec<u8>,
    proof: Vec<u8>,
    new_device: DeviceId,
}

impl Team {
    fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    fn migrate(&self) -> Result<()> {
        let sql = self.sql();
        let all = [
            SCHEMA,
            updates::SCHEMA,
            push::SCHEMA,
            usage::SCHEMA,
            files::SCHEMA,
            pruning::SCHEMA,
        ]
        .concat();
        for stmt in all.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            sql.exec(stmt, None)?;
        }
        Ok(())
    }

    async fn route(&self, mut req: Request) -> ApiResult<Response> {
        let path = req.path();
        let method = req.method();
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();

        if method == Method::Post && path == REGISTER_PATH {
            let secret = req
                .headers()
                .get(trillo_protocol::TEAM_SECRET_HEADER)?
                .unwrap_or_default();
            let body: RegisterRequest = json_body(&mut req).await?;
            return self.register(&secret, body);
        }

        // Releases come from CI, which proves itself with the update key
        // instead of a device token; a device being linked has no token yet
        // and proves itself with the secret of its claim.
        match (&method, parts.as_slice()) {
            (Method::Post, ["api", "v1", "links", link, "claim"]) => {
                let link = link.to_string();
                let body: ClaimLink = json_body(&mut req).await?;
                return self.claim_link(&link, body);
            }
            (Method::Post, ["api", "v1", "links", link, "result"]) => {
                let link = link.to_string();
                let body: CollectLink = json_body(&mut req).await?;
                return self.collect_link(&link, body);
            }
            (Method::Put, ["api", "v1", "updates", "files", sha]) => {
                let sha = sha.to_string();
                return self.upload_update_file(&mut req, &sha).await;
            }
            (Method::Post, ["api", "v1", "updates"]) => {
                let signed = json_body(&mut req).await?;
                return self.publish_update(signed);
            }
            // The Android app is public: it holds nothing but the address
            // of this server, and a phone downloads it before it has an account.
            (Method::Get, ["api", "v1", "app"]) => return self.app_info(),
            (Method::Get, ["api", "v1", "app", "android"]) => return self.android_app(),
            // Read by CI with the team code: no device of its own.
            (Method::Get, ["api", "v1", "usage"]) => {
                let secret = req
                    .headers()
                    .get(trillo_protocol::TEAM_SECRET_HEADER)?
                    .unwrap_or_default();
                return self.usage_totals(&secret);
            }
            _ => {}
        }

        let caller = if path == SOCKET_PATH {
            self.authenticate_socket(&req)?
        } else {
            self.authenticate(&req)?
        };
        match (method, parts.as_slice()) {
            (Method::Post, ["api", "v1", "links"]) => self.create_link(&caller),
            (Method::Get, ["api", "v1", "links", link]) => self.link_state(&caller, link),
            (Method::Post, ["api", "v1", "links", link, "confirm"]) => {
                let link = link.to_string();
                let body: ConfirmLink = json_body(&mut req).await?;
                self.confirm_link(&caller, &link, body)
            }
            (Method::Get, ["api", "v1", "devices"]) => ok_json(&self.devices(&caller)?),
            (Method::Delete, ["api", "v1", "devices", device]) => {
                self.remove_device(&caller, device)
            }
            (Method::Put, ["api", "v1", "devices", device, "history"]) => {
                let device = device.to_string();
                let bytes = req.bytes().await?;
                self.leave_history(&caller, &device, bytes)
            }
            (Method::Get, ["api", "v1", "history"]) => self.waiting_history(&caller),
            (Method::Delete, ["api", "v1", "history"]) => {
                self.drop_history(&caller.device)?;
                Ok(Response::empty()?)
            }
            (Method::Post, ["api", "v1", "socket", "ticket"]) => self.socket_ticket(&caller),
            (Method::Get, ["api", "v1", "users"]) => ok_json(&self.users()?),
            (Method::Put, ["api", "v1", "me"]) => {
                let body: UpdateMe = json_body(&mut req).await?;
                self.update_me(&caller, body)
            }
            (Method::Post, ["api", "v1", "key-packages"]) => {
                let body: UploadKeyPackages = json_body(&mut req).await?;
                self.upload_key_packages(&caller, body)
            }
            (Method::Get, ["api", "v1", "key-packages"]) => ok_json(&KeyPackageCount {
                remaining: self.key_package_count(&caller.device)?,
            }),
            (Method::Post, ["api", "v1", "key-packages", "claim"]) => {
                let body: ClaimKeyPackages = json_body(&mut req).await?;
                self.claim_key_packages(&caller, body)
            }
            (Method::Post, ["api", "v1", "chats"]) => {
                let body: CreateChat = json_body(&mut req).await?;
                self.create_chat(&caller, body)
            }
            (Method::Get, ["api", "v1", "chats"]) => ok_json(&self.my_chats(&caller)?),
            (Method::Post, ["api", "v1", "chats", chat, "call"]) => self.call_token(&caller, chat),
            (Method::Post, ["api", "v1", "calls", "usage"]) => {
                let report = json_body(&mut req).await?;
                self.add_call_usage(report)
            }
            (Method::Post, ["api", "v1", "chats", chat, "leave"]) => self.leave_chat(&caller, chat),
            (Method::Delete, ["api", "v1", "chats", chat]) => self.delete_chat(&caller, chat),
            (Method::Post, ["api", "v1", "me", "chats", chat]) => {
                let chat = chat.to_string();
                let body: MyChat = json_body(&mut req).await?;
                self.my_chat(&caller, &chat, body)
            }
            (Method::Post, ["api", "v1", "chats", chat, "messages"]) => {
                let chat = chat.to_string();
                let body: SendMessage = json_body(&mut req).await?;
                self.send_message(&caller, &chat, body)
            }
            (Method::Get, ["api", "v1", "events"]) => {
                let url = req.url()?;
                let mut after = 0i64;
                let mut limit = PAGE_SIZE;
                let mut version = 1u32;
                for (k, v) in url.query_pairs() {
                    match k.as_ref() {
                        "v" => version = v.parse().unwrap_or(1),
                        "after" => after = v.parse().map_err(|_| bad("after non valido"))?,
                        "limit" => {
                            limit = v.parse::<i64>().unwrap_or(PAGE_SIZE).clamp(1, PAGE_SIZE)
                        }
                        _ => {}
                    }
                }
                self.note_seen(&caller, after)?;
                self.prune_messages()?;
                ok_json(&self.events(&caller, after, limit, version)?)
            }
            (Method::Get, ["api", "v1", "socket"]) => self.open_socket(&req, &caller),
            (Method::Get, ["api", "v1", "preview"]) => {
                let url = req.url()?;
                let wanted = url
                    .query_pairs()
                    .find(|(k, _)| k == "url")
                    .map(|(_, v)| v.into_owned())
                    .ok_or_else(|| bad("url mancante"))?;
                match preview::read(&wanted).await {
                    Some(page) => ok_json(&page),
                    None => Err(ApiError(422, "anteprima non disponibile")),
                }
            }
            (Method::Post, ["api", "v1", "blobs"]) => {
                let url = req.url()?;
                let param = |name: &str| {
                    url.query_pairs()
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.into_owned())
                };
                let (chat, device) = (param("chat"), param("for"));
                let audience = self.audience_of(&caller, chat.as_deref(), device.as_deref())?;
                let bytes = req.bytes().await?;
                self.store_blob(&caller, bytes, &audience)
            }
            (Method::Post, ["api", "v1", "blobs", id, "share"]) => {
                let url = req.url()?;
                let chat = url
                    .query_pairs()
                    .find(|(k, _)| k == "chat")
                    .map(|(_, v)| v.into_owned())
                    .ok_or_else(|| bad("chat mancante"))?;
                self.share_blob(&caller, id, &chat)
            }
            (Method::Post, ["api", "v1", "files", "keeper"]) => self.keep_files(&caller),
            (Method::Get, ["api", "v1", "blobs", id]) => self.load_blob(&caller, id),
            (Method::Get, ["api", "v1", "push"]) => self.push_key(),
            (Method::Put, ["api", "v1", "push"]) => {
                // Where its notifications open: the address this device
                // reached the server at.
                let origin = req.url()?.origin().ascii_serialization();
                let body: PushSubscription = json_body(&mut req).await?;
                self.subscribe_push(&caller, &origin, body)
            }
            (Method::Delete, ["api", "v1", "push"]) => {
                self.unsubscribe_push(&caller.device)?;
                Ok(Response::empty()?)
            }
            (Method::Get, ["api", "v1", "updates"]) => self.latest_update(),
            (Method::Get, ["api", "v1", "updates", "files", sha]) => self.update_file(sha),
            _ => Err(ApiError(404, "indirizzo sconosciuto")),
        }
    }

    // ---- accounts -------------------------------------------------------

    fn register(&self, secret: &str, body: RegisterRequest) -> ApiResult<Response> {
        let expected = self
            .env
            .secret("TRILLO_TEAM_SECRET")
            .map(|s| s.to_string())
            .map_err(|_| ApiError(500, "server non configurato"))?;
        if !constant_time_eq(secret.as_bytes(), expected.as_bytes()) {
            return Err(ApiError(401, "codice del team non valido"));
        }
        let name = clean_name(&body.display_name, 80).ok_or(bad("nome non valido"))?;
        let device_name = clean_name(&body.device_name, 80).unwrap_or_else(|| "Computer".into());
        let user = format!("u_{}", hex(&random_bytes(8)));
        let device = format!("d_{}", hex(&random_bytes(8)));
        let token = hex(&random_bytes(32));
        let now = now_ms();
        let sql = self.sql();
        sql.exec(
            "INSERT INTO users(id, name, created_at) VALUES (?, ?, ?)",
            vec![user.clone().into(), name.into(), now.into()],
        )?;
        sql.exec(
            "INSERT INTO devices(id, user_id, name, token_hash, created_at) VALUES (?, ?, ?, ?, ?)",
            vec![
                device.clone().into(),
                user.clone().into(),
                device_name.into(),
                token_hash(&token).into(),
                now.into(),
            ],
        )?;
        let caller = Caller {
            user: user.clone(),
            device: device.clone(),
        };
        self.announce_user(&caller)?;
        ok_json(&RegisterResponse {
            user_id: user,
            device_id: device,
            token,
        })
    }

    fn authenticate(&self, req: &Request) -> ApiResult<Caller> {
        let header = req.headers().get("authorization")?.unwrap_or_default();
        let token = header.strip_prefix("Bearer ").unwrap_or_default();
        if token.is_empty() {
            return Err(ApiError(401, "accesso richiesto"));
        }
        let rows = query(
            &self.sql(),
            "SELECT id, user_id FROM devices WHERE token_hash = ?",
            vec![token_hash(token).into()],
        )?;
        let row = rows
            .first()
            .ok_or(ApiError(401, "dispositivo non riconosciuto"))?;
        self.seen(Caller {
            device: text(row, 0),
            user: text(row, 1),
        })
    }

    fn seen(&self, caller: Caller) -> ApiResult<Caller> {
        self.sql().exec(
            "UPDATE devices SET last_seen = ? WHERE id = ?",
            vec![now_ms().into(), caller.device.clone().into()],
        )?;
        Ok(caller)
    }

    /// A browser cannot set headers on a WebSocket: it asks for a ticket
    /// with its token, then connects with `?ticket=`. A ticket opens one
    /// connection and soon expires, so an address that ends up in a log
    /// gives nothing away.
    fn authenticate_socket(&self, req: &Request) -> ApiResult<Caller> {
        let ticket = req
            .url()?
            .query_pairs()
            .find(|(k, _)| k == "ticket")
            .map(|(_, v)| v.into_owned());
        let Some(ticket) = ticket else {
            return self.authenticate(req);
        };
        let sql = self.sql();
        let hash = token_hash(&ticket);
        let rows = query(
            &sql,
            "SELECT t.device_id, d.user_id FROM socket_tickets t \
             JOIN devices d ON d.id = t.device_id WHERE t.hash = ? AND t.expires_at > ?",
            vec![hash.clone().into(), now_ms().into()],
        )?;
        sql.exec(
            "DELETE FROM socket_tickets WHERE hash = ?",
            vec![hash.into()],
        )?;
        let row = rows
            .first()
            .ok_or(ApiError(401, "biglietto scaduto: riprova"))?;
        self.seen(Caller {
            device: text(row, 0),
            user: text(row, 1),
        })
    }

    fn socket_ticket(&self, caller: &Caller) -> ApiResult<Response> {
        let sql = self.sql();
        let now = now_ms();
        sql.exec(
            "DELETE FROM socket_tickets WHERE expires_at <= ?",
            vec![now.into()],
        )?;
        let ticket = hex(&random_bytes(32));
        sql.exec(
            "INSERT INTO socket_tickets(hash, device_id, expires_at) VALUES (?, ?, ?)",
            vec![
                token_hash(&ticket).into(),
                caller.device.clone().into(),
                (now + SOCKET_TICKET_LIFETIME_MS).into(),
            ],
        )?;
        ok_json(&SocketTicket { ticket })
    }

    // ---- one more device for an account ----------------------------------
    //
    // The device already signed in opens a request; the new one claims it
    // with a proof only the first can check (see `trillo_crypto::link`); the
    // person confirms on the first device; the new one collects its token.
    // The server creates the device only at that last step and never keeps
    // a token in the clear.

    fn create_link(&self, caller: &Caller) -> ApiResult<Response> {
        let sql = self.sql();
        let now = now_ms();
        if self.device_count(&caller.user)? >= MAX_DEVICES {
            return Err(ApiError(
                409,
                "hai già il massimo dei dispositivi: scollegane uno",
            ));
        }
        // One request at a time for each person, and no stale ones around.
        sql.exec(
            "DELETE FROM links WHERE user_id = ? OR expires_at <= ?",
            vec![caller.user.clone().into(), now.into()],
        )?;
        let link = format!("l_{}", hex(&random_bytes(16)));
        let expires_at = now + LINK_LIFETIME_MS;
        sql.exec(
            "INSERT INTO links(id, user_id, expires_at, status) VALUES (?, ?, ?, 'open')",
            vec![
                link.clone().into(),
                caller.user.clone().into(),
                expires_at.into(),
            ],
        )?;
        ok_json(&LinkCreated {
            link_id: link,
            expires_at,
        })
    }

    /// The row of a link request that has not expired.
    fn link(&self, link: &str) -> ApiResult<LinkRow> {
        let rows = query(
            &self.sql(),
            "SELECT user_id, expires_at, status, device_name, claim_hash, proof, new_device \
             FROM links WHERE id = ? AND expires_at > ?",
            vec![link.into(), now_ms().into()],
        )?;
        let row = rows.first().ok_or(ApiError(
            404,
            "codice scaduto: generane un altro dal computer",
        ))?;
        Ok(LinkRow {
            user: text(row, 0),
            expires_at: int(row, 1),
            status: text(row, 2),
            device_name: text(row, 3),
            claim_hash: blob(row, 4),
            proof: blob(row, 5),
            new_device: text(row, 6),
        })
    }

    fn claim_link(&self, link: &str, body: ClaimLink) -> ApiResult<Response> {
        let row = self.link(link)?;
        if row.status != "open" {
            return Err(ApiError(
                409,
                "codice già usato: generane un altro dal computer",
            ));
        }
        let name =
            clean_name(&body.device_name, 80).ok_or(bad("nome del dispositivo non valido"))?;
        // The name is part of what the proof covers: store it as sent.
        if name != body.device_name || body.claim_hash.len() != 32 || body.proof.len() != 32 {
            return Err(bad("richiesta non valida"));
        }
        self.sql().exec(
            "UPDATE links SET status = 'claimed', device_name = ?, claim_hash = ?, proof = ? \
             WHERE id = ?",
            vec![
                name.into(),
                body.claim_hash.into(),
                body.proof.into(),
                link.into(),
            ],
        )?;
        Ok(Response::empty()?)
    }

    fn link_state(&self, caller: &Caller, link: &str) -> ApiResult<Response> {
        let row = self.link(link)?;
        if row.user != caller.user {
            return Err(ApiError(404, "codice sconosciuto"));
        }
        let status = match row.status.as_str() {
            "open" => LinkStatus::Open,
            "claimed" => LinkStatus::Claimed,
            "confirmed" => LinkStatus::Confirmed,
            _ => LinkStatus::Refused,
        };
        ok_json(&LinkState {
            status,
            expires_at: row.expires_at,
            claim: (status != LinkStatus::Open).then_some(ClaimLink {
                device_name: row.device_name,
                claim_hash: row.claim_hash,
                proof: row.proof,
            }),
        })
    }

    fn confirm_link(&self, caller: &Caller, link: &str, body: ConfirmLink) -> ApiResult<Response> {
        let row = self.link(link)?;
        if row.user != caller.user {
            return Err(ApiError(404, "codice sconosciuto"));
        }
        if row.status != "claimed" {
            return Err(ApiError(409, "nessun dispositivo in attesa di conferma"));
        }
        let sql = self.sql();
        if !body.accept {
            sql.exec(
                "UPDATE links SET status = 'refused' WHERE id = ?",
                vec![link.into()],
            )?;
            return ok_json(&LinkAnswered { device_id: None });
        }
        let device = format!("d_{}", hex(&random_bytes(8)));
        sql.exec(
            "UPDATE links SET status = 'confirmed', new_device = ? WHERE id = ?",
            vec![device.clone().into(), link.into()],
        )?;
        ok_json(&LinkAnswered {
            device_id: Some(device),
        })
    }

    fn collect_link(&self, link: &str, body: CollectLink) -> ApiResult<Response> {
        let row = self.link(link)?;
        let hash = Sha256::digest(&body.claim_secret);
        if row.claim_hash.is_empty() || !constant_time_eq(&hash, &row.claim_hash) {
            return Err(ApiError(403, "questo codice è di un altro dispositivo"));
        }
        let sql = self.sql();
        match row.status.as_str() {
            "claimed" => ok_json(&LinkOutcome::Pending),
            "confirmed" => {
                if self.device_count(&row.user)? >= MAX_DEVICES {
                    return Err(ApiError(
                        409,
                        "hai già il massimo dei dispositivi: scollegane uno",
                    ));
                }
                let token = hex(&random_bytes(32));
                let now = now_ms();
                sql.exec(
                    "INSERT INTO devices(id, user_id, name, token_hash, created_at) \
                     VALUES (?, ?, ?, ?, ?)",
                    vec![
                        row.new_device.clone().into(),
                        row.user.clone().into(),
                        row.device_name.into(),
                        token_hash(&token).into(),
                        now.into(),
                    ],
                )?;
                // What was said before today reaches this device from the
                // person's other device, not from the log: it could not
                // read it anyway.
                let last = query(&sql, "SELECT COALESCE(MAX(seq), 0) FROM events", vec![])?;
                sql.exec(
                    "INSERT INTO device_start(device_id, seq) VALUES (?, ?)",
                    vec![
                        row.new_device.clone().into(),
                        last.first().map(|r| int(r, 0)).unwrap_or(0).into(),
                    ],
                )?;
                sql.exec("DELETE FROM links WHERE id = ?", vec![link.into()])?;
                ok_json(&LinkOutcome::Ready {
                    user_id: row.user,
                    device_id: row.new_device,
                    token,
                })
            }
            _ => {
                sql.exec("DELETE FROM links WHERE id = ?", vec![link.into()])?;
                ok_json(&LinkOutcome::Refused)
            }
        }
    }

    fn device_count(&self, user: &str) -> ApiResult<usize> {
        let rows = query(
            &self.sql(),
            "SELECT COUNT(*) FROM devices WHERE user_id = ?",
            vec![user.into()],
        )?;
        Ok(rows.first().map(|r| int(r, 0)).unwrap_or(0) as usize)
    }

    fn devices(&self, caller: &Caller) -> ApiResult<Vec<DeviceInfo>> {
        Ok(query(
            &self.sql(),
            "SELECT id, name, created_at, last_seen FROM devices WHERE user_id = ? \
             ORDER BY created_at, id",
            vec![caller.user.clone().into()],
        )?
        .iter()
        .map(|r| DeviceInfo {
            device_id: text(r, 0),
            name: text(r, 1),
            created_at: int(r, 2),
            last_seen: matches!(r.get(3), Some(SqlStorageValue::Integer(_))).then(|| int(r, 3)),
            current: text(r, 0) == caller.device,
        })
        .collect())
    }

    /// Signs a device of the caller's account out for good. Its place in the
    /// encrypted conversations is taken away by the person's other devices.
    fn remove_device(&self, caller: &Caller, device: &str) -> ApiResult<Response> {
        let sql = self.sql();
        let mine = query(
            &sql,
            "SELECT 1 FROM devices WHERE id = ? AND user_id = ?",
            vec![device.into(), caller.user.clone().into()],
        )?;
        if mine.is_empty() {
            return Err(ApiError(404, "dispositivo sconosciuto"));
        }
        if self.device_count(&caller.user)? <= 1 {
            return Err(ApiError(
                409,
                "è il tuo unico dispositivo: non puoi scollegarlo",
            ));
        }
        for table in ["key_packages", "device_start", "socket_tickets"] {
            sql.exec(
                &format!("DELETE FROM {table} WHERE device_id = ?"),
                vec![device.into()],
            )?;
        }
        sql.exec("DELETE FROM devices WHERE id = ?", vec![device.into()])?;
        self.drop_history(device)?;
        self.unsubscribe_push(device)?;
        self.forget_keeper(device)?;
        for ws in self.state.get_websockets_with_tag(&format!("d:{device}")) {
            let _ = ws.close(Some(4001), Some("dispositivo scollegato"));
        }
        // From a device that stays, so that the one removed is not named
        // as the sender of anything.
        let announcer = if caller.device == device {
            let rows = query(
                &sql,
                "SELECT id FROM devices WHERE user_id = ? ORDER BY created_at, id LIMIT 1",
                vec![caller.user.clone().into()],
            )?;
            Caller {
                user: caller.user.clone(),
                device: rows.first().map(|r| text(r, 0)).unwrap_or_default(),
            }
        } else {
            Caller {
                user: caller.user.clone(),
                device: caller.device.clone(),
            }
        };
        self.announce_user(&announcer)?;
        Ok(Response::empty()?)
    }

    fn user_info(&self, user: &str) -> ApiResult<Option<UserInfo>> {
        let rows = query(
            &self.sql(),
            "SELECT id, name, presence, status, avatar FROM users WHERE id = ?",
            vec![user.into()],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let devices = query(
            &self.sql(),
            "SELECT id FROM devices WHERE user_id = ? ORDER BY created_at",
            vec![user.into()],
        )?
        .iter()
        .map(|r| text(r, 0))
        .collect();
        Ok(Some(UserInfo {
            user_id: text(row, 0),
            display_name: text(row, 1),
            presence: presence_from(&text(row, 2)),
            status_text: text(row, 3),
            avatar: opt_text(row, 4),
            devices,
        }))
    }

    fn users(&self) -> ApiResult<Vec<UserInfo>> {
        let ids: Vec<String> = query(&self.sql(), "SELECT id FROM users ORDER BY name", vec![])?
            .iter()
            .map(|r| text(r, 0))
            .collect();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(info) = self.user_info(&id)? {
                out.push(info);
            }
        }
        Ok(out)
    }

    fn update_me(&self, caller: &Caller, body: UpdateMe) -> ApiResult<Response> {
        let sql = self.sql();
        if let Some(name) = body.display_name {
            let name = clean_name(&name, 80).ok_or(bad("nome non valido"))?;
            sql.exec(
                "UPDATE users SET name = ? WHERE id = ?",
                vec![name.into(), caller.user.clone().into()],
            )?;
        }
        if let Some(presence) = body.presence {
            sql.exec(
                "UPDATE users SET presence = ? WHERE id = ?",
                vec![presence_name(presence).into(), caller.user.clone().into()],
            )?;
        }
        if let Some(status) = body.status_text {
            if status.chars().count() > 120 {
                return Err(bad("messaggio di stato troppo lungo"));
            }
            sql.exec(
                "UPDATE users SET status = ? WHERE id = ?",
                vec![status.into(), caller.user.clone().into()],
            )?;
        }
        if let Some(avatar) = body.avatar {
            // A photo is a small file this person uploaded themselves.
            if let Some(id) = &avatar {
                let mine = query(
                    &sql,
                    "SELECT size FROM blobs WHERE id = ? AND uploader = ?",
                    vec![id.clone().into(), caller.user.clone().into()],
                )?
                .first()
                .map(|row| int(row, 0));
                match mine {
                    Some(size) if size as usize <= MAX_PHOTO_SIZE => {}
                    _ => return Err(bad("foto non valida")),
                }
            }
            sql.exec(
                "UPDATE users SET avatar = ? WHERE id = ?",
                vec![avatar.into(), caller.user.clone().into()],
            )?;
        }
        let info = self.announce_user(caller)?;
        ok_json(&info)
    }

    /// Logs the caller's current entry so every device updates its directory.
    fn announce_user(&self, caller: &Caller) -> ApiResult<UserInfo> {
        let info = self
            .user_info(&caller.user)?
            .ok_or(ApiError(500, "utente scomparso"))?;
        self.append(caller, None, None, &EventBody::User { user: info.clone() })?;
        Ok(info)
    }

    // ---- MLS key packages ----------------------------------------------

    fn upload_key_packages(&self, caller: &Caller, body: UploadKeyPackages) -> ApiResult<Response> {
        if body.key_packages.len() > 100 {
            return Err(bad("troppi key package in una volta"));
        }
        let sql = self.sql();
        let first_upload = query(
            &sql,
            "SELECT 1 FROM key_packages WHERE device_id = ? LIMIT 1",
            vec![caller.device.clone().into()],
        )?
        .is_empty();
        for kp in body.key_packages {
            if kp.len() > 16 * 1024 {
                return Err(bad("key package troppo grande"));
            }
            sql.exec(
                "INSERT INTO key_packages(device_id, data, last_resort) VALUES (?, ?, 0)",
                vec![caller.device.clone().into(), kp.into()],
            )?;
        }
        if let Some(kp) = body.last_resort {
            sql.exec(
                "DELETE FROM key_packages WHERE device_id = ? AND last_resort = 1",
                vec![caller.device.clone().into()],
            )?;
            sql.exec(
                "INSERT INTO key_packages(device_id, data, last_resort) VALUES (?, ?, 1)",
                vec![caller.device.clone().into(), kp.into()],
            )?;
        }
        // A new device can be added to chats only from now on: tell the
        // others again, so the team chat picks it up straight away.
        if first_upload {
            self.announce_user(caller)?;
        }
        ok_json(&KeyPackageCount {
            remaining: self.key_package_count(&caller.device)?,
        })
    }

    fn key_package_count(&self, device: &str) -> ApiResult<u32> {
        let rows = query(
            &self.sql(),
            "SELECT COUNT(*) FROM key_packages WHERE device_id = ? AND last_resort = 0",
            vec![device.into()],
        )?;
        Ok(rows.first().map(|r| int(r, 0)).unwrap_or(0) as u32)
    }

    fn claim_key_packages(&self, caller: &Caller, body: ClaimKeyPackages) -> ApiResult<Response> {
        let sql = self.sql();
        // (user, device) of everything asked for, each device once.
        let mut wanted: Vec<(UserId, DeviceId)> = vec![];
        for user in body.user_ids.iter().take(50) {
            let devices = query(
                &sql,
                "SELECT id FROM devices WHERE user_id = ? ORDER BY created_at, id",
                vec![user.clone().into()],
            )?;
            for d in devices {
                wanted.push((user.clone(), text(&d, 0)));
            }
        }
        for device in body.device_ids.iter().take(50) {
            let rows = query(
                &sql,
                "SELECT user_id FROM devices WHERE id = ?",
                vec![device.clone().into()],
            )?;
            if let Some(row) = rows.first() {
                wanted.push((text(row, 0), device.clone()));
            }
        }
        let mut packages = vec![];
        let mut missing = vec![];
        let mut done: Vec<DeviceId> = vec![];
        for (user, device) in wanted {
            // Nobody needs a key package of the device they are using.
            if device == caller.device || done.contains(&device) {
                continue;
            }
            done.push(device.clone());
            // A one-time package if there is one, else the last-resort one.
            let rows = query(
                &sql,
                "SELECT id, data, last_resort FROM key_packages WHERE device_id = ? \
                 ORDER BY last_resort ASC, id ASC LIMIT 1",
                vec![device.clone().into()],
            )?;
            match rows.first() {
                Some(row) => {
                    if int(row, 2) == 0 {
                        sql.exec(
                            "DELETE FROM key_packages WHERE id = ?",
                            vec![int(row, 0).into()],
                        )?;
                    }
                    packages.push(DeviceKeyPackage {
                        user_id: user,
                        device_id: device,
                        key_package: blob(row, 1),
                    });
                }
                None => missing.push(device),
            }
        }
        ok_json(&ClaimedKeyPackages { packages, missing })
    }

    // ---- conversations ---------------------------------------------------

    fn create_chat(&self, caller: &Caller, body: CreateChat) -> ApiResult<Response> {
        let chat = format!("c_{}", hex(&random_bytes(8)));
        let sql = self.sql();
        // One team chat per server. The object handles one request at a
        // time, so checking first is enough.
        if body.kind == ChatKind::Team
            && !query(&sql, "SELECT id FROM chats WHERE kind = 'team'", vec![])?.is_empty()
        {
            return Err(ApiError(409, "il gruppo del team esiste già"));
        }
        sql.exec(
            "INSERT INTO chats(id, kind, epoch, created_by, created_at) VALUES (?, ?, 0, ?, ?)",
            vec![
                chat.clone().into(),
                kind_name(body.kind).into(),
                caller.user.clone().into(),
                now_ms().into(),
            ],
        )?;
        sql.exec(
            "INSERT INTO chat_members(chat_id, user_id, joined_seq) VALUES (?, ?, 0)",
            vec![chat.clone().into(), caller.user.clone().into()],
        )?;
        ok_json(&ChatInfo {
            chat_id: chat,
            kind: body.kind,
            members: vec![caller.user.clone()],
            epoch: 0,
            created_by: Some(caller.user.clone()),
        })
    }

    /// A LiveKit token for the call of a chat: only its members get one, so
    /// the room of a chat is closed to the rest of the team. The media is
    /// end-to-end encrypted anyway (the key comes from the chat's MLS group).
    fn call_token(&self, caller: &Caller, chat: &str) -> ApiResult<Response> {
        let info = self.live_chat(chat)?;
        if !info.members.contains(&caller.user) {
            return Err(ApiError(403, "non fai parte di questa conversazione"));
        }
        let name = self
            .user_info(&caller.user)?
            .map(|u| u.display_name)
            .unwrap_or_else(|| "Collega".into());
        let config = crate::config(&self.env).map_err(|missing| {
            worker::console_error!("impostazione mancante: {missing}");
            ApiError(500, "chiamate non configurate sul server")
        })?;
        let request = trillo_protocol::CallTokenRequest {
            room: chat.to_string(),
            // One LiveKit participant per device; the user id comes first so
            // the call can show the person's name and photo.
            identity: format!("{}:{}", caller.user, caller.device),
            display_name: name,
        };
        let now = (now_ms() / 1000) as u64;
        let answer = trillo_tokens::issue_for_member(&config, &request, now)
            .map_err(|r| ApiError(r.status, r.message))?;
        ok_json(&answer)
    }

    fn chat_info(&self, chat: &str) -> ApiResult<Option<ChatInfo>> {
        let rows = query(
            &self.sql(),
            "SELECT id, kind, epoch, created_by FROM chats WHERE id = ?",
            vec![chat.into()],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        Ok(Some(ChatInfo {
            chat_id: text(row, 0),
            kind: kind_from(&text(row, 1)),
            epoch: int(row, 2) as u64,
            members: self.current_members(chat)?,
            created_by: Some(text(row, 3)),
        }))
    }

    /// A chat that exists and was not deleted.
    fn live_chat(&self, chat: &str) -> ApiResult<ChatInfo> {
        if self.deleted(chat)? {
            return Err(ApiError(410, "questo gruppo è stato eliminato"));
        }
        self.chat_info(chat)?
            .ok_or(ApiError(404, "conversazione inesistente"))
    }

    fn deleted(&self, chat: &str) -> ApiResult<bool> {
        Ok(!query(
            &self.sql(),
            "SELECT chat_id FROM deleted_chats WHERE chat_id = ?",
            vec![chat.into()],
        )?
        .is_empty())
    }

    /// Leaves a group: from now on its messages are not for the caller.
    /// The event goes out first, so the caller's other devices see it too.
    fn leave_chat(&self, caller: &Caller, chat: &str) -> ApiResult<Response> {
        let info = self.live_chat(chat)?;
        if !info.members.contains(&caller.user) {
            return Err(ApiError(403, "non fai parte di questa conversazione"));
        }
        match info.kind {
            ChatKind::Team => return Err(ApiError(403, "dal gruppo del team non si esce")),
            ChatKind::Direct => return Err(ApiError(403, "da una chat a due non si esce")),
            ChatKind::Group => {}
        }
        let seq = self.append(
            caller,
            Some(chat),
            None,
            &EventBody::Left {
                chat_id: chat.to_string(),
            },
        )?;
        self.sql().exec(
            "UPDATE chat_members SET left_seq = ? WHERE chat_id = ? AND user_id = ? \
             AND left_seq IS NULL",
            vec![seq.into(), chat.into(), caller.user.clone().into()],
        )?;
        Ok(Response::empty()?)
    }

    /// Deletes a group for everyone: only who created it, never the team.
    /// Its members are told, then nothing of it stays here but the mark
    /// that it is gone.
    fn delete_chat(&self, caller: &Caller, chat: &str) -> ApiResult<Response> {
        let info = self.live_chat(chat)?;
        if info.kind != ChatKind::Group {
            return Err(ApiError(403, "si possono eliminare solo i gruppi"));
        }
        if info.created_by.as_deref() != Some(caller.user.as_str()) {
            return Err(ApiError(
                403,
                "solo chi ha creato il gruppo può eliminarlo per tutti",
            ));
        }
        let seq = self.append(
            caller,
            Some(chat),
            None,
            &EventBody::ChatDeleted {
                chat_id: chat.to_string(),
            },
        )?;
        let sql = self.sql();
        sql.exec(
            "INSERT OR IGNORE INTO deleted_chats(chat_id, by_user, at) VALUES (?, ?, ?)",
            vec![chat.into(), caller.user.clone().into(), now_ms().into()],
        )?;
        sql.exec(
            "UPDATE chat_members SET left_seq = ? WHERE chat_id = ? AND left_seq IS NULL",
            vec![seq.into(), chat.into()],
        )?;
        // The messages were encrypted, but they go all the same: only the
        // news of the deletion stays, for the devices still to hear it.
        sql.exec(
            "DELETE FROM events WHERE chat_id = ? AND seq < ?",
            vec![chat.into(), seq.into()],
        )?;
        sql.exec("DELETE FROM trilli WHERE chat_id = ?", vec![chat.into()])?;
        Ok(Response::empty()?)
    }

    /// Archived, cleared or a message deleted on one device: the caller's
    /// other devices are told.
    fn my_chat(&self, caller: &Caller, chat: &str, body: MyChat) -> ApiResult<Response> {
        if body.archived.is_none() && body.cleared_through.is_none() && body.hidden.is_none() {
            return Err(bad("niente da cambiare"));
        }
        if body
            .hidden
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 128)
        {
            return Err(bad("messaggio non valido"));
        }
        if self.chat_info(chat)?.is_none() && !self.deleted(chat)? {
            return Err(ApiError(404, "conversazione inesistente"));
        }
        let event = EventBody::MyChat {
            chat_id: chat.to_string(),
            archived: body.archived,
            cleared_through: body.cleared_through,
            hidden: body.hidden,
        };
        let devices: Vec<String> = query(
            &self.sql(),
            "SELECT id FROM devices WHERE user_id = ? AND id != ?",
            vec![caller.user.clone().into(), caller.device.clone().into()],
        )?
        .iter()
        .map(|r| text(r, 0))
        .collect();
        for device in devices {
            self.append(caller, None, Some(&device), &event)?;
        }
        Ok(Response::empty()?)
    }

    fn current_members(&self, chat: &str) -> ApiResult<Vec<UserId>> {
        Ok(query(
            &self.sql(),
            "SELECT user_id FROM chat_members WHERE chat_id = ? AND left_seq IS NULL",
            vec![chat.into()],
        )?
        .iter()
        .map(|r| text(r, 0))
        .collect())
    }

    fn my_chats(&self, caller: &Caller) -> ApiResult<Vec<ChatInfo>> {
        let ids: Vec<String> = query(
            &self.sql(),
            "SELECT chat_id FROM chat_members WHERE user_id = ? AND left_seq IS NULL",
            vec![caller.user.clone().into()],
        )?
        .iter()
        .map(|r| text(r, 0))
        .collect();
        let mut out = vec![];
        for id in ids {
            if let Some(info) = self.chat_info(&id)? {
                out.push(info);
            }
        }
        Ok(out)
    }

    fn send_message(&self, caller: &Caller, chat: &str, body: SendMessage) -> ApiResult<Response> {
        if body.payload.len() > 256 * 1024 {
            return Err(bad("messaggio troppo grande"));
        }
        let info = self.live_chat(chat)?;
        if !info.members.contains(&caller.user) {
            return Err(ApiError(403, "non fai parte di questa conversazione"));
        }
        if info.kind == ChatKind::Team && !body.remove_members.is_empty() {
            return Err(ApiError(403, "dal gruppo del team non si toglie nessuno"));
        }
        let trillo = body.kind == MessageKind::Application && body.notify == Some(Notify::Trillo);
        if trillo {
            self.check_trillo(caller, chat)?;
        }
        let sql = self.sql();
        let mut epoch = info.epoch;
        if body.kind == MessageKind::Commit {
            if body.epoch != info.epoch {
                return Err(ApiError(
                    409,
                    "la conversazione è cambiata: aggiorna e riprova",
                ));
            }
            epoch += 1;
            sql.exec(
                "UPDATE chats SET epoch = ? WHERE id = ?",
                vec![(epoch as i64).into(), chat.into()],
            )?;
        }
        let seq = self.append(
            caller,
            Some(chat),
            None,
            &EventBody::Message {
                chat_id: chat.to_string(),
                kind: body.kind,
                epoch: body.epoch,
                payload: body.payload,
            },
        )?;
        if body.kind == MessageKind::Commit {
            for user in &body.remove_members {
                sql.exec(
                    "UPDATE chat_members SET left_seq = ? WHERE chat_id = ? AND user_id = ? \
                     AND left_seq IS NULL",
                    vec![seq.into(), chat.into(), user.clone().into()],
                )?;
            }
            if let Some(welcome) = body.welcome {
                for device in &body.welcome_to {
                    self.append(
                        caller,
                        Some(chat),
                        Some(device),
                        &EventBody::Welcome {
                            chat_id: chat.to_string(),
                            kind: info.kind,
                            payload: welcome.clone(),
                        },
                    )?;
                }
            }
            for user in &body.add_members {
                if info.members.contains(user) || self.user_info(user)?.is_none() {
                    continue;
                }
                // They join after the commit that adds them: they start from
                // the Welcome, not from the commit itself.
                sql.exec(
                    "INSERT INTO chat_members(chat_id, user_id, joined_seq) VALUES (?, ?, ?)",
                    vec![chat.into(), user.clone().into(), (seq + 1).into()],
                )?;
            }
        }
        if trillo {
            sql.exec(
                "INSERT OR REPLACE INTO trilli(chat_id, user_id, at) VALUES (?, ?, ?)",
                vec![chat.into(), caller.user.clone().into(), now_ms().into()],
            )?;
        }
        if body.kind == MessageKind::Application
            && let Some(about) = body.notify
        {
            self.notify(caller, chat, info.kind, about);
        }
        ok_json(&Sent {
            seq: seq as u64,
            epoch,
        })
    }

    /// One trillo a minute per person in each chat (`TRILLO_INTERVAL_MS`):
    /// the app waits on its own, this stops one that does not.
    fn check_trillo(&self, caller: &Caller, chat: &str) -> ApiResult<()> {
        let last = query(
            &self.sql(),
            "SELECT at FROM trilli WHERE chat_id = ? AND user_id = ?",
            vec![chat.into(), caller.user.clone().into()],
        )?
        .first()
        .map(|r| int(r, 0));
        let left = last.map_or(0, |at| at + trillo_protocol::TRILLO_INTERVAL_MS - now_ms());
        if left > 0 {
            return Err(ApiError(429, "aspetta un minuto tra un trillo e l'altro"));
        }
        Ok(())
    }

    // ---- the event log ---------------------------------------------------

    /// Appends an event and pushes it to the connected devices that may see it.
    fn append(
        &self,
        caller: &Caller,
        chat: Option<&str>,
        target_device: Option<&str>,
        body: &EventBody,
    ) -> ApiResult<i64> {
        let at = now_ms();
        let body_json =
            serde_json::to_string(body).map_err(|_| ApiError(500, "evento non valido"))?;
        let sql = self.sql();
        sql.exec(
            "INSERT INTO events(at, sender_user, sender_device, chat_id, target_device, body) \
             VALUES (?, ?, ?, ?, ?, ?)",
            vec![
                at.into(),
                caller.user.clone().into(),
                caller.device.clone().into(),
                chat.map(str::to_string).into(),
                target_device.map(str::to_string).into(),
                body_json.into(),
            ],
        )?;
        let seq = int(&query(&sql, "SELECT last_insert_rowid()", vec![])?[0], 0);
        let event = Event {
            seq: seq as u64,
            at,
            sender_user: caller.user.clone(),
            sender_device: caller.device.clone(),
            body: body.clone(),
        };
        self.push(&event, chat, target_device);
        Ok(seq)
    }

    fn push(&self, event: &Event, chat: Option<&str>, target_device: Option<&str>) {
        let Ok(text) = serde_json::to_string(event) else {
            return;
        };
        let sockets = match (target_device, chat) {
            (Some(device), _) => self.state.get_websockets_with_tag(&format!("d:{device}")),
            (None, Some(chat)) => {
                let members = self.current_members(chat).unwrap_or_default();
                members
                    .iter()
                    .flat_map(|u| self.state.get_websockets_with_tag(&format!("u:{u}")))
                    .collect()
            }
            (None, None) => self.state.get_websockets(),
        };
        for ws in sockets {
            let _ = ws.send_with_str(&text);
        }
    }

    fn events(
        &self,
        caller: &Caller,
        after: i64,
        limit: i64,
        version: u32,
    ) -> ApiResult<EventsPage> {
        let rows = query(
            &self.sql(),
            "SELECT e.seq, e.at, e.sender_user, e.sender_device, e.body FROM events e \
             WHERE e.seq > ?1 AND ( \
               e.target_device = ?2 \
               OR (e.target_device IS NULL AND e.chat_id IS NULL) \
               OR (e.target_device IS NULL \
                 AND e.seq > COALESCE((SELECT seq FROM device_start WHERE device_id = ?2), 0) \
                 AND EXISTS ( \
                 SELECT 1 FROM chat_members m WHERE m.chat_id = e.chat_id AND m.user_id = ?3 \
                 AND m.joined_seq <= e.seq AND (m.left_seq IS NULL OR e.seq <= m.left_seq))) \
             ) AND (?5 >= 2 OR e.body LIKE '{\"type\":\"message\"%' \
               OR e.body LIKE '{\"type\":\"welcome\"%' OR e.body LIKE '{\"type\":\"user\"%') \
             ORDER BY e.seq LIMIT ?4",
            vec![
                after.into(),
                caller.device.clone().into(),
                caller.user.clone().into(),
                (limit + 1).into(),
                i64::from(version).into(),
            ],
        )?;
        let more = rows.len() as i64 > limit;
        let events = rows
            .iter()
            .take(limit as usize)
            .filter_map(|r| {
                Some(Event {
                    seq: int(r, 0) as u64,
                    at: int(r, 1),
                    sender_user: text(r, 2),
                    sender_device: text(r, 3),
                    body: serde_json::from_str(&text(r, 4)).ok()?,
                })
            })
            .collect();
        Ok(EventsPage { events, more })
    }

    fn open_socket(&self, req: &Request, caller: &Caller) -> ApiResult<Response> {
        let upgrade = req.headers().get("upgrade")?.unwrap_or_default();
        if !upgrade.eq_ignore_ascii_case("websocket") {
            return Err(ApiError(426, "serve una connessione WebSocket"));
        }
        let pair = WebSocketPair::new()?;
        // Hibernation: the object can sleep while sockets stay open.
        self.state.accept_websocket_with_tags(
            &pair.server,
            &[
                &format!("u:{}", caller.user),
                &format!("d:{}", caller.device),
            ],
        );
        let _ = pair.server.serialize_attachment(now_ms() as f64);
        Ok(Response::from_websocket(pair.client)?)
    }

    // ---- encrypted files -------------------------------------------------

    fn store_blob(
        &self,
        caller: &Caller,
        bytes: Vec<u8>,
        audience: &files::Audience,
    ) -> ApiResult<Response> {
        if bytes.is_empty() || bytes.len() > MAX_BLOB_SIZE {
            return Err(ApiError(413, "file vuoto o troppo grande (massimo 50 MB)"));
        }
        // Room first: what was delivered goes before what comes.
        self.sweep_files()?;
        let id = format!("b_{}", hex(&random_bytes(12)));
        let sql = self.sql();
        sql.exec(
            "INSERT INTO blobs(id, size, uploader, created_at) VALUES (?, ?, ?, ?)",
            vec![
                id.clone().into(),
                (bytes.len() as i64).into(),
                caller.user.clone().into(),
                now_ms().into(),
            ],
        )?;
        for (i, chunk) in bytes.chunks(CHUNK).enumerate() {
            sql.exec(
                "INSERT INTO blob_chunks(blob_id, idx, data) VALUES (?, ?, ?)",
                vec![id.clone().into(), (i as i64).into(), chunk.to_vec().into()],
            )?;
        }
        self.start_life(caller, &id, audience)?;
        ok_json(&BlobUploaded {
            blob_id: id,
            size: bytes.len() as u64,
        })
    }

    /// The chat history one device leaves for another device of the same
    /// account: sealed bytes, kept until that device takes them.
    fn leave_history(&self, caller: &Caller, device: &str, bytes: Vec<u8>) -> ApiResult<Response> {
        let sql = self.sql();
        let mine = query(
            &sql,
            "SELECT 1 FROM devices WHERE id = ? AND user_id = ?",
            vec![device.into(), caller.user.clone().into()],
        )?;
        if mine.is_empty() || device == caller.device {
            return Err(ApiError(404, "dispositivo sconosciuto"));
        }
        if bytes.is_empty() || bytes.len() > MAX_BLOB_SIZE {
            return Err(ApiError(413, "cronologia vuota o troppo grande"));
        }
        // The ones nobody came for.
        let stale = query(
            &sql,
            "SELECT device_id FROM histories WHERE created_at < ?",
            vec![(now_ms() - HISTORY_LIFETIME_MS).into()],
        )?;
        for row in &stale {
            self.drop_history(&text(row, 0))?;
        }
        self.drop_history(device)?;
        sql.exec(
            "INSERT INTO histories(device_id, created_at) VALUES (?, ?)",
            vec![device.into(), now_ms().into()],
        )?;
        for (i, chunk) in bytes.chunks(CHUNK).enumerate() {
            sql.exec(
                "INSERT INTO history_chunks(device_id, idx, data) VALUES (?, ?, ?)",
                vec![device.into(), (i as i64).into(), chunk.to_vec().into()],
            )?;
        }
        Ok(Response::empty()?)
    }

    fn waiting_history(&self, caller: &Caller) -> ApiResult<Response> {
        let Some(mut res) = self.stream_chunks(Chunks::History, &caller.device)? else {
            return Err(ApiError(404, "nessuna cronologia in attesa"));
        };
        res.headers_mut()
            .set("content-type", "application/octet-stream")?;
        res.headers_mut().set("cache-control", "no-store")?;
        Ok(res)
    }

    fn drop_history(&self, device: &str) -> ApiResult<()> {
        let sql = self.sql();
        for table in ["histories", "history_chunks"] {
            sql.exec(
                &format!("DELETE FROM {table} WHERE device_id = ?"),
                vec![device.into()],
            )?;
        }
        Ok(())
    }

    /// A stored file as a response that reads one chunk at a time. Read
    /// whole (the rows, a copy, then the response) a file took about four
    /// times its size in memory, and a 58 MB installer went well past the
    /// 128 MB a Durable Object may use: the download failed every time.
    /// `None` when nothing is stored under `key`.
    fn stream_chunks(&self, chunks: Chunks, key: &str) -> ApiResult<Option<Response>> {
        let (table, column) = chunks.table();
        let sql = self.sql();
        let rows = query(
            &sql,
            &format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?"),
            vec![key.into()],
        )?;
        let count = rows.first().map(|r| int(r, 0)).unwrap_or(0);
        if count == 0 {
            return Ok(None);
        }
        let key = key.to_string();
        let select = format!("SELECT data FROM {table} WHERE {column} = ? AND idx = ?");
        let parts = futures_util::stream::unfold(0i64, move |idx| {
            let chunk = (idx < count).then(|| {
                query(&sql, &select, vec![key.clone().into(), idx.into()])
                    .map(|rows| rows.first().map(|r| blob(r, 0)).unwrap_or_default())
            });
            async move {
                match chunk? {
                    Ok(data) => Some((Ok::<_, worker::Error>(data), idx + 1)),
                    // Stop after the first error: the client sees a cut file.
                    Err(e) => Some((Err(e), count)),
                }
            }
        });
        Ok(Some(Response::from_stream(parts)?))
    }

    fn load_blob(&self, caller: &Caller, id: &str) -> ApiResult<Response> {
        self.sweep_files()?;
        let Some(mut res) = self.stream_chunks(Chunks::Blob, id)? else {
            return Err(ApiError(404, "file inesistente"));
        };
        self.fetched(caller, id)?;
        res.headers_mut()
            .set("content-type", "application/octet-stream")?;
        // Encrypted and never changed: cache freely.
        res.headers_mut()
            .set("cache-control", "private, max-age=31536000, immutable")?;
        Ok(res)
    }
}

/// The tables that keep files in chunks of [`CHUNK`] bytes, numbered by `idx`.
#[derive(Clone, Copy)]
enum Chunks {
    Blob,
    History,
}

impl Chunks {
    fn table(self) -> (&'static str, &'static str) {
        match self {
            Chunks::Blob => ("blob_chunks", "blob_id"),
            Chunks::History => ("history_chunks", "device_id"),
        }
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users(
  id TEXT PRIMARY KEY, name TEXT NOT NULL,
  presence TEXT NOT NULL DEFAULT 'automatic', status TEXT NOT NULL DEFAULT '',
  avatar TEXT, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS devices(
  id TEXT PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL,
  token_hash BLOB NOT NULL UNIQUE, created_at INTEGER NOT NULL, last_seen INTEGER);
CREATE TABLE IF NOT EXISTS key_packages(
  id INTEGER PRIMARY KEY AUTOINCREMENT, device_id TEXT NOT NULL,
  data BLOB NOT NULL, last_resort INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS key_packages_device ON key_packages(device_id, last_resort, id);
CREATE TABLE IF NOT EXISTS chats(
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, epoch INTEGER NOT NULL DEFAULT 0,
  created_by TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS chat_members(
  chat_id TEXT NOT NULL, user_id TEXT NOT NULL,
  joined_seq INTEGER NOT NULL, left_seq INTEGER);
CREATE INDEX IF NOT EXISTS chat_members_chat ON chat_members(chat_id, user_id);
CREATE TABLE IF NOT EXISTS events(
  seq INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL,
  sender_user TEXT NOT NULL, sender_device TEXT NOT NULL,
  chat_id TEXT, target_device TEXT, body TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS events_chat ON events(chat_id, seq);
CREATE TABLE IF NOT EXISTS blobs(
  id TEXT PRIMARY KEY, size INTEGER NOT NULL, uploader TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS blob_chunks(
  blob_id TEXT NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY(blob_id, idx));
CREATE TABLE IF NOT EXISTS histories(device_id TEXT PRIMARY KEY, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS history_chunks(
  device_id TEXT NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY(device_id, idx));
CREATE TABLE IF NOT EXISTS links(
  id TEXT PRIMARY KEY, user_id TEXT NOT NULL, expires_at INTEGER NOT NULL,
  status TEXT NOT NULL, device_name TEXT, claim_hash BLOB, proof BLOB, new_device TEXT);
CREATE TABLE IF NOT EXISTS device_start(
  device_id TEXT PRIMARY KEY, seq INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS trilli(
  chat_id TEXT NOT NULL, user_id TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY(chat_id, user_id));
CREATE TABLE IF NOT EXISTS deleted_chats(
  chat_id TEXT PRIMARY KEY, by_user TEXT NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS socket_tickets(
  hash BLOB PRIMARY KEY, device_id TEXT NOT NULL, expires_at INTEGER NOT NULL);
";

// ---- small helpers -------------------------------------------------------

fn bad(msg: &'static str) -> ApiError {
    ApiError(400, msg)
}

async fn json_body<T: serde::de::DeserializeOwned>(req: &mut Request) -> ApiResult<T> {
    req.json().await.map_err(|_| bad("richiesta non valida"))
}

fn ok_json<T: serde::Serialize>(value: &T) -> ApiResult<Response> {
    Ok(Response::from_json(value)?)
}

type Row = Vec<SqlStorageValue>;

fn query(sql: &SqlStorage, q: &str, binds: Vec<SqlStorageValue>) -> Result<Vec<Row>> {
    sql.exec(q, binds)?.raw().collect()
}

fn text(row: &Row, i: usize) -> String {
    opt_text(row, i).unwrap_or_default()
}

fn opt_text(row: &Row, i: usize) -> Option<String> {
    match row.get(i) {
        Some(SqlStorageValue::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn int(row: &Row, i: usize) -> i64 {
    match row.get(i) {
        Some(SqlStorageValue::Integer(n)) => *n,
        Some(SqlStorageValue::Float(f)) => *f as i64,
        _ => 0,
    }
}

fn blob(row: &Row, i: usize) -> Vec<u8> {
    match row.get(i) {
        Some(SqlStorageValue::Blob(b)) => b.clone(),
        _ => vec![],
    }
}

fn now_ms() -> i64 {
    worker::Date::now().as_millis() as i64
}

/// Cryptographically secure random bytes from the Workers runtime.
fn random_bytes(n: u32) -> Vec<u8> {
    let array = js_sys::Uint8Array::new_with_length(n);
    let crypto = js_sys::Reflect::get(&js_sys::global(), &"crypto".into())
        .expect("Workers always provide crypto");
    let get: js_sys::Function = js_sys::Reflect::get(&crypto, &"getRandomValues".into())
        .expect("crypto.getRandomValues exists")
        .into();
    get.call1(&crypto, &array)
        .expect("getRandomValues does not fail for 64 bytes or less");
    array.to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn clean_name(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    (!s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control))
        .then(|| s.to_string())
}

fn presence_name(p: Presence) -> &'static str {
    match p {
        Presence::Automatic => "automatic",
        Presence::Available => "available",
        Presence::Busy => "busy",
        Presence::DoNotDisturb => "do_not_disturb",
        Presence::Away => "away",
        Presence::Invisible => "invisible",
    }
}

fn presence_from(s: &str) -> Presence {
    serde_json::from_value(serde_json::Value::String(s.to_string())).unwrap_or_default()
}

fn kind_name(k: ChatKind) -> &'static str {
    match k {
        ChatKind::Direct => "direct",
        ChatKind::Group => "group",
        ChatKind::Team => "team",
    }
}

fn kind_from(s: &str) -> ChatKind {
    match s {
        "direct" => ChatKind::Direct,
        "team" => ChatKind::Team,
        _ => ChatKind::Group,
    }
}
