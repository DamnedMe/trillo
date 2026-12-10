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

mod updates;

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

impl Team {
    fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    fn migrate(&self) -> Result<()> {
        let sql = self.sql();
        let all = [SCHEMA, updates::SCHEMA].concat();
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
        // instead of a device token.
        match (&method, parts.as_slice()) {
            (Method::Put, ["api", "v1", "updates", "files", sha]) => {
                let sha = sha.to_string();
                return self.upload_update_file(&mut req, &sha).await;
            }
            (Method::Post, ["api", "v1", "updates"]) => {
                let signed = json_body(&mut req).await?;
                return self.publish_update(signed);
            }
            _ => {}
        }

        let caller = self.authenticate(&req)?;
        match (method, parts.as_slice()) {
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
                self.claim_key_packages(body)
            }
            (Method::Post, ["api", "v1", "chats"]) => {
                let body: CreateChat = json_body(&mut req).await?;
                self.create_chat(&caller, body)
            }
            (Method::Get, ["api", "v1", "chats"]) => ok_json(&self.my_chats(&caller)?),
            (Method::Post, ["api", "v1", "chats", chat, "call"]) => self.call_token(&caller, chat),
            (Method::Post, ["api", "v1", "chats", chat, "messages"]) => {
                let chat = chat.to_string();
                let body: SendMessage = json_body(&mut req).await?;
                self.send_message(&caller, &chat, body)
            }
            (Method::Get, ["api", "v1", "events"]) => {
                let url = req.url()?;
                let mut after = 0i64;
                let mut limit = PAGE_SIZE;
                for (k, v) in url.query_pairs() {
                    match k.as_ref() {
                        "after" => after = v.parse().map_err(|_| bad("after non valido"))?,
                        "limit" => {
                            limit = v.parse::<i64>().unwrap_or(PAGE_SIZE).clamp(1, PAGE_SIZE)
                        }
                        _ => {}
                    }
                }
                ok_json(&self.events(&caller, after, limit)?)
            }
            (Method::Get, ["api", "v1", "socket"]) => self.open_socket(&req, &caller),
            (Method::Post, ["api", "v1", "blobs"]) => {
                let bytes = req.bytes().await?;
                self.store_blob(&caller, bytes)
            }
            (Method::Get, ["api", "v1", "blobs", id]) => self.load_blob(id),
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
        // Browsers cannot set headers on WebSockets; the desktop client can,
        // but accept `?token=` too for tools like websocat.
        let token = match header.strip_prefix("Bearer ") {
            Some(t) => t.to_string(),
            None => req
                .url()?
                .query_pairs()
                .find(|(k, _)| k == "token")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default(),
        };
        if token.is_empty() {
            return Err(ApiError(401, "accesso richiesto"));
        }
        let rows = query(
            &self.sql(),
            "SELECT id, user_id FROM devices WHERE token_hash = ?",
            vec![token_hash(&token).into()],
        )?;
        let row = rows
            .first()
            .ok_or(ApiError(401, "dispositivo non riconosciuto"))?;
        let caller = Caller {
            device: text(row, 0),
            user: text(row, 1),
        };
        self.sql().exec(
            "UPDATE devices SET last_seen = ? WHERE id = ?",
            vec![now_ms().into(), caller.device.clone().into()],
        )?;
        Ok(caller)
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

    fn claim_key_packages(&self, body: ClaimKeyPackages) -> ApiResult<Response> {
        let sql = self.sql();
        let mut packages = vec![];
        let mut missing = vec![];
        for user in body.user_ids.iter().take(50) {
            let devices = query(
                &sql,
                "SELECT id FROM devices WHERE user_id = ?",
                vec![user.clone().into()],
            )?;
            for d in devices {
                let device = text(&d, 0);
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
                            user_id: user.clone(),
                            device_id: device,
                            key_package: blob(row, 1),
                        });
                    }
                    None => missing.push(device),
                }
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
        })
    }

    /// A LiveKit token for the call of a chat: only its members get one, so
    /// the room of a chat is closed to the rest of the team. The media is
    /// end-to-end encrypted anyway (the key comes from the chat's MLS group).
    fn call_token(&self, caller: &Caller, chat: &str) -> ApiResult<Response> {
        let info = self
            .chat_info(chat)?
            .ok_or(ApiError(404, "conversazione inesistente"))?;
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
            "SELECT id, kind, epoch FROM chats WHERE id = ?",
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
        }))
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
        let info = self
            .chat_info(chat)?
            .ok_or(ApiError(404, "conversazione inesistente"))?;
        if !info.members.contains(&caller.user) {
            return Err(ApiError(403, "non fai parte di questa conversazione"));
        }
        if info.kind == ChatKind::Team && !body.remove_members.is_empty() {
            return Err(ApiError(403, "dal gruppo del team non si toglie nessuno"));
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
        ok_json(&Sent {
            seq: seq as u64,
            epoch,
        })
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

    fn events(&self, caller: &Caller, after: i64, limit: i64) -> ApiResult<EventsPage> {
        let rows = query(
            &self.sql(),
            "SELECT e.seq, e.at, e.sender_user, e.sender_device, e.body FROM events e \
             WHERE e.seq > ?1 AND ( \
               e.target_device = ?2 \
               OR (e.target_device IS NULL AND e.chat_id IS NULL) \
               OR (e.target_device IS NULL AND EXISTS ( \
                 SELECT 1 FROM chat_members m WHERE m.chat_id = e.chat_id AND m.user_id = ?3 \
                 AND m.joined_seq <= e.seq AND (m.left_seq IS NULL OR e.seq <= m.left_seq))) \
             ) ORDER BY e.seq LIMIT ?4",
            vec![
                after.into(),
                caller.device.clone().into(),
                caller.user.clone().into(),
                (limit + 1).into(),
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
        Ok(Response::from_websocket(pair.client)?)
    }

    // ---- encrypted files -------------------------------------------------

    fn store_blob(&self, caller: &Caller, bytes: Vec<u8>) -> ApiResult<Response> {
        if bytes.is_empty() || bytes.len() > MAX_BLOB_SIZE {
            return Err(ApiError(413, "file vuoto o troppo grande (massimo 50 MB)"));
        }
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
        ok_json(&BlobUploaded {
            blob_id: id,
            size: bytes.len() as u64,
        })
    }

    fn load_blob(&self, id: &str) -> ApiResult<Response> {
        let rows = query(
            &self.sql(),
            "SELECT data FROM blob_chunks WHERE blob_id = ? ORDER BY idx",
            vec![id.into()],
        )?;
        if rows.is_empty() {
            return Err(ApiError(404, "file inesistente"));
        }
        let mut out = Vec::new();
        for r in &rows {
            out.extend_from_slice(&blob(r, 0));
        }
        let mut res = Response::from_bytes(out)?;
        res.headers_mut()
            .set("content-type", "application/octet-stream")?;
        // Encrypted and never changed: cache freely.
        res.headers_mut()
            .set("cache-control", "private, max-age=31536000, immutable")?;
        Ok(res)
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
