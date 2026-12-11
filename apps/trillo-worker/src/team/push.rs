//! Notifications for the phones that have Trillo closed (web push, ADR 015).
//!
//! A phone leaves here the address its browser's push service gave it.
//! When a message that makes noise arrives and that phone is not
//! connected, the server sends that address a notification: who wrote and
//! in which conversation, sealed for that one browser (`trillo-push`).
//! What was written the server cannot say, because it cannot read it.
//!
//! The server's key towards the push services is made here on first use
//! and never leaves this database.

use sha2::{Digest, Sha256};
use trillo_protocol::Presence;
use trillo_protocol::api::*;
use trillo_push::{About, PASS_SECONDS, Place, VapidKey};
use worker::{Fetch, Headers, Method, Request, RequestInit, Response, SqlStorage, js_sys};

use super::{
    ApiError, ApiResult, Caller, Team, bad, blob, int, now_ms, ok_json, presence_from, query,
    random_bytes, text,
};

/// A connected device is told on its connection, not with a notification.
/// One whose connection has said nothing for this long is taken as gone:
/// a phone in a pocket stops the page without closing its connection.
/// (Devices say "ping" every 30 seconds.)
const SILENT_AFTER_MS: i64 = 75_000;
/// A pass is used for half its life, then made again.
const PASS_REUSE_MS: i64 = (PASS_SECONDS as i64) * 1000 / 2;
/// How long a push service keeps a notification for a phone that is off.
const KEEP_MESSAGE_S: u32 = 24 * 3600;
const KEEP_TRILLO_S: u32 = 3600;
/// A call that rang a minute ago is over or under way: no point in ringing.
const KEEP_CALL_S: u32 = 60;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS push_key(
  id INTEGER PRIMARY KEY CHECK (id = 1), secret BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS push_subs(
  device_id TEXT PRIMARY KEY, user_id TEXT NOT NULL, endpoint TEXT NOT NULL,
  p256dh BLOB NOT NULL, auth BLOB NOT NULL, origin TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS push_subs_user ON push_subs(user_id);
CREATE TABLE IF NOT EXISTS push_muted(
  device_id TEXT NOT NULL, chat_id TEXT NOT NULL, PRIMARY KEY(device_id, chat_id));
CREATE TABLE IF NOT EXISTS push_passes(
  audience TEXT PRIMARY KEY, pass TEXT NOT NULL, made_at INTEGER NOT NULL);
";

/// One notification on its way to one push service.
struct Delivery {
    device: DeviceId,
    endpoint: String,
    pass: String,
    body: Vec<u8>,
    keep_s: u32,
    topic: String,
}

impl Team {
    /// Whether an address on this machine counts as a push service: only
    /// where the automatic tests say so (they play the push service).
    fn push_local(&self) -> bool {
        self.env
            .var("TRILLO_PUSH_LOCAL")
            .is_ok_and(|v| v.to_string() == "1")
    }

    /// The server's key towards the push services, made on first use.
    fn push_identity(&self) -> ApiResult<VapidKey> {
        let sql = self.sql();
        let rows = query(&sql, "SELECT secret FROM push_key WHERE id = 1", vec![])?;
        if let Some(key) = rows.first().and_then(|r| VapidKey::from_bytes(&blob(r, 0))) {
            return Ok(key);
        }
        // 32 random bytes are a valid key but for a handful in 2^128.
        for _ in 0..4 {
            let secret = random_bytes(32);
            if let Some(key) = VapidKey::from_bytes(&secret) {
                sql.exec(
                    "INSERT OR REPLACE INTO push_key(id, secret) VALUES (1, ?)",
                    vec![secret.into()],
                )?;
                return Ok(key);
            }
        }
        Err(ApiError(500, "chiave delle notifiche non creata"))
    }

    /// `GET /api/v1/push`
    pub(super) fn push_key(&self) -> ApiResult<Response> {
        ok_json(&PushKey {
            key: self.push_identity()?.public(),
        })
    }

    /// `PUT /api/v1/push`: where this device wants its notifications, and
    /// for which conversations it wants none.
    pub(super) fn subscribe_push(
        &self,
        caller: &Caller,
        origin: &str,
        body: PushSubscription,
    ) -> ApiResult<Response> {
        if body.endpoint.len() > 2048
            || trillo_push::audience(&body.endpoint, self.push_local()).is_none()
        {
            return Err(bad("servizio di notifiche non riconosciuto"));
        }
        let (Some(p256dh), Some(auth)) = (
            trillo_push::decode(&body.p256dh),
            trillo_push::decode(&body.auth),
        ) else {
            return Err(bad("chiavi delle notifiche non valide"));
        };
        // A trial run now, rather than a failure at the first message.
        if trillo_push::seal(&p256dh, &auth, b"", &[1u8; 32], &[0u8; 16]).is_err() {
            return Err(bad("chiavi delle notifiche non valide"));
        }
        if body.muted.len() > MAX_PUSH_MUTED || body.muted.iter().any(|c| c.len() > 64) {
            return Err(bad("troppe conversazioni silenziate"));
        }
        let sql = self.sql();
        // One browser, one device: if this browser used to be another
        // device (an account removed and made again), that one stops.
        sql.exec(
            "DELETE FROM push_muted WHERE device_id IN \
             (SELECT device_id FROM push_subs WHERE endpoint = ?1 AND device_id != ?2)",
            vec![body.endpoint.clone().into(), caller.device.clone().into()],
        )?;
        sql.exec(
            "DELETE FROM push_subs WHERE endpoint = ?1 AND device_id != ?2",
            vec![body.endpoint.clone().into(), caller.device.clone().into()],
        )?;
        sql.exec(
            "INSERT OR REPLACE INTO push_subs(device_id, user_id, endpoint, p256dh, auth, origin, \
             created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            vec![
                caller.device.clone().into(),
                caller.user.clone().into(),
                body.endpoint.into(),
                p256dh.into(),
                auth.into(),
                origin.into(),
                now_ms().into(),
            ],
        )?;
        sql.exec(
            "DELETE FROM push_muted WHERE device_id = ?",
            vec![caller.device.clone().into()],
        )?;
        for chat in body.muted {
            sql.exec(
                "INSERT OR IGNORE INTO push_muted(device_id, chat_id) VALUES (?, ?)",
                vec![caller.device.clone().into(), chat.into()],
            )?;
        }
        Ok(Response::empty()?)
    }

    /// `DELETE /api/v1/push`, and whenever a device goes.
    pub(super) fn unsubscribe_push(&self, device: &str) -> ApiResult<()> {
        let sql = self.sql();
        for table in ["push_subs", "push_muted"] {
            sql.exec(
                &format!("DELETE FROM {table} WHERE device_id = ?"),
                vec![device.into()],
            )?;
        }
        Ok(())
    }

    /// Whether a device is listening on its live connection right now.
    fn is_listening(&self, device: &str, now: i64) -> bool {
        self.state
            .get_websockets_with_tag(&format!("d:{device}"))
            .iter()
            .any(|ws| {
                // No note of when it last spoke: opened by an older
                // version of this code, taken as listening.
                ws.deserialize_attachment::<f64>()
                    .ok()
                    .flatten()
                    .is_none_or(|heard| now - (heard as i64) < SILENT_AFTER_MS)
            })
    }

    /// The pass for one push service, kept for hours: the services ask
    /// not to be shown a new one at every message.
    fn push_pass(
        &self,
        key: &VapidKey,
        audience: &str,
        subject: &str,
        now: i64,
    ) -> ApiResult<String> {
        let sql = self.sql();
        let rows = query(
            &sql,
            "SELECT pass, made_at FROM push_passes WHERE audience = ?",
            vec![audience.into()],
        )?;
        if let Some(row) = rows.first()
            && now - int(row, 1) < PASS_REUSE_MS
            && now >= int(row, 1)
        {
            return Ok(text(row, 0));
        }
        let pass = key.pass(audience, subject, (now / 1000) as u64);
        sql.exec(
            "INSERT OR REPLACE INTO push_passes(audience, pass, made_at) VALUES (?, ?, ?)",
            vec![audience.into(), pass.clone().into(), now.into()],
        )?;
        Ok(pass)
    }

    /// Tells the phones of a conversation's other members that are not
    /// listening. Never fails the message it is about: a notification
    /// that cannot be sent is noted in the log and that is all.
    pub(super) fn notify(&self, caller: &Caller, chat: &str, kind: ChatKind, about: Notify) {
        match self.notifications(caller, chat, kind, about) {
            Ok(deliveries) if !deliveries.is_empty() => {
                self.state.wait_until(deliver(self.sql(), deliveries));
            }
            Ok(_) => {}
            Err(ApiError(_, why)) => worker::console_error!("notifiche non preparate: {why}"),
        }
    }

    fn notifications(
        &self,
        caller: &Caller,
        chat: &str,
        kind: ChatKind,
        about: Notify,
    ) -> ApiResult<Vec<Delivery>> {
        let sql = self.sql();
        // My own other devices are not told of what I do.
        let rows = query(
            &sql,
            "SELECT s.device_id, s.endpoint, s.p256dh, s.auth, s.origin, u.presence, \
               EXISTS(SELECT 1 FROM push_muted q WHERE q.device_id = s.device_id AND q.chat_id = ?1) \
             FROM push_subs s JOIN users u ON u.id = s.user_id \
             WHERE s.user_id != ?2 AND s.user_id IN \
               (SELECT user_id FROM chat_members WHERE chat_id = ?1 AND left_seq IS NULL)",
            vec![chat.into(), caller.user.clone().into()],
        )?;
        if rows.is_empty() {
            return Ok(vec![]);
        }
        let from = self
            .user_info(&caller.user)?
            .map(|u| u.display_name)
            .unwrap_or_default();
        let about = match about {
            Notify::Message | Notify::Other => About::Message,
            Notify::Trillo => About::Trillo,
            Notify::Call => About::Call { video: false },
            Notify::VideoCall => About::Call { video: true },
        };
        let place = match kind {
            ChatKind::Direct => Place::Direct,
            ChatKind::Group => Place::Group,
            ChatKind::Team => Place::Team,
        };
        let (word, keep_s) = match about {
            About::Message => ("message", KEEP_MESSAGE_S),
            About::Trillo => ("trillo", KEEP_TRILLO_S),
            About::Call { .. } => ("call", KEEP_CALL_S),
        };
        // What a push service may drop when a newer one of the same kind
        // for the same conversation arrives before the phone wakes up. It
        // sees this label, so the label says nothing: a digest.
        let topic = hex32(&Sha256::digest(format!("{word}:{chat}").as_bytes()));
        let now = now_ms();
        let local = self.push_local();
        let mut key = None;
        let mut deliveries = Vec::new();
        for row in &rows {
            let device = text(row, 0);
            // As on the computer: "do not disturb" silences everything, a
            // silenced conversation only its messages.
            let quiet = presence_from(&text(row, 5)) == Presence::DoNotDisturb
                || (int(row, 6) != 0 && about == About::Message);
            if quiet || self.is_listening(&device, now) {
                continue;
            }
            let endpoint = text(row, 1);
            let Some(audience) = trillo_push::audience(&endpoint, local) else {
                continue;
            };
            let origin = text(row, 4);
            let plain = trillo_push::notification(&origin, chat, &from, about, place);
            let (random, salt) = (random_bytes(32), random_bytes(16));
            let (Ok(ephemeral), Ok(salt)) = (
                <[u8; 32]>::try_from(random.as_slice()),
                <[u8; 16]>::try_from(salt.as_slice()),
            ) else {
                continue;
            };
            let body =
                match trillo_push::seal(&blob(row, 2), &blob(row, 3), &plain, &ephemeral, &salt) {
                    Ok(body) => body,
                    Err(e) => {
                        worker::console_error!("notifica non cifrata: {e}");
                        continue;
                    }
                };
            let key = match &key {
                Some(key) => key,
                None => key.insert(self.push_identity()?),
            };
            deliveries.push(Delivery {
                device,
                pass: self.push_pass(key, &audience, &origin, now)?,
                endpoint,
                body,
                keep_s,
                topic: topic.clone(),
            });
        }
        Ok(deliveries)
    }
}

/// Hands the notifications to the push services, after the sender has
/// had its answer. A push service that says "this browser is gone" (404,
/// 410) ends that subscription.
async fn deliver(sql: SqlStorage, deliveries: Vec<Delivery>) {
    for delivery in deliveries {
        match post(&delivery).await {
            Ok(status) if (200..300).contains(&status) => {}
            Ok(404 | 410) => {
                // Only if the device has not subscribed anew meanwhile.
                let gone = sql.exec(
                    "DELETE FROM push_subs WHERE device_id = ? AND endpoint = ?",
                    vec![
                        delivery.device.clone().into(),
                        delivery.endpoint.clone().into(),
                    ],
                );
                if gone.is_err() {
                    worker::console_error!("notifiche: iscrizione scaduta non tolta");
                }
            }
            // The address itself is a secret of the phone: not in the log.
            Ok(status) => worker::console_error!("notifica rifiutata dal servizio: {status}"),
            Err(e) => worker::console_error!("notifica non consegnata: {e}"),
        }
    }
}

async fn post(delivery: &Delivery) -> worker::Result<u16> {
    let headers = Headers::new();
    headers.set("authorization", &delivery.pass)?;
    headers.set("content-encoding", "aes128gcm")?;
    headers.set("content-type", "application/octet-stream")?;
    headers.set("ttl", &delivery.keep_s.to_string())?;
    headers.set("urgency", "high")?;
    headers.set("topic", &delivery.topic)?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(
            js_sys::Uint8Array::from(delivery.body.as_slice()).into(),
        ));
    let request = Request::new_with_init(&delivery.endpoint, &init)?;
    Ok(Fetch::Request(request).send().await?.status_code())
}

/// 32 characters a push service takes as a topic.
fn hex32(digest: &[u8]) -> String {
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}
