//! Old messages leave the server (ADR 023).
//!
//! Every device keeps its own decrypted archive, and a message the server
//! still holds cannot be read again later anyway (MLS changes keys as it
//! goes): once every device has received a message, the server's copy only
//! takes room. So a message older than [`MESSAGE_LIFETIME_MS`] that every
//! device in use has fetched goes.
//!
//! Only messages: commits, welcomes and the other events stay, small as
//! they are, because a device needs every change of a group, in order, to
//! stay in it.
//!
//! "Fetched" is what a device asks for: `GET /api/v1/events?after=N` says
//! it has everything up to N. A device not heard from in
//! [`MESSAGE_LIFETIME_MS`] does not hold the others back: when it comes
//! back it finds the old messages gone (the backup of the chats, or the
//! history of another device of the same person, has them).

use super::{ApiResult, Caller, Team, int, now_ms, query};

/// How long a message stays on the server at least.
const MESSAGE_LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How often the old messages are looked for, at most.
const PRUNE_EVERY_MS: i64 = 60 * 60 * 1000;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS device_seen(
  device_id TEXT PRIMARY KEY, seq INTEGER NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS chores(name TEXT PRIMARY KEY, at INTEGER NOT NULL);
";

impl Team {
    /// The calling device has every event up to `after`.
    pub(super) fn note_seen(&self, caller: &Caller, after: i64) -> ApiResult<()> {
        self.sql().exec(
            "INSERT INTO device_seen(device_id, seq, at) VALUES (?, ?, ?) \
             ON CONFLICT(device_id) DO UPDATE SET seq = MAX(seq, excluded.seq), at = excluded.at",
            vec![caller.device.clone().into(), after.into(), now_ms().into()],
        )?;
        Ok(())
    }

    /// Takes away, at most once an hour, the messages every device in use
    /// has had for [`MESSAGE_LIFETIME_MS`]. Returns how many went.
    pub(super) fn prune_messages(&self) -> ApiResult<i64> {
        let sql = self.sql();
        let now = now_ms();
        let (lifetime, every) = self.message_lifetime();
        let last = query(&sql, "SELECT at FROM chores WHERE name = 'prune'", vec![])?;
        if last.first().is_some_and(|r| now - int(r, 0) < every) {
            return Ok(0);
        }
        sql.exec(
            "INSERT INTO chores(name, at) VALUES ('prune', ?) \
             ON CONFLICT(name) DO UPDATE SET at = excluded.at",
            vec![now.into()],
        )?;
        let old = now - lifetime;
        // The least any device in use has; one that never said, nothing.
        let reach = query(
            &sql,
            "SELECT MIN(COALESCE(s.seq, 0)) FROM devices d \
             LEFT JOIN device_seen s ON s.device_id = d.id \
             WHERE COALESCE(s.at, d.last_seen, d.created_at) >= ?",
            vec![old.into()],
        )?;
        let reach = reach.first().map(|r| int(r, 0)).unwrap_or(0);
        if reach <= 0 {
            return Ok(0);
        }
        let before = query(&sql, "SELECT COUNT(*) FROM events", vec![])?;
        sql.exec(
            "DELETE FROM events WHERE seq <= ? AND at < ? \
             AND body LIKE '{\"type\":\"message\",%' \
             AND body LIKE '%\"kind\":\"application\"%'",
            vec![reach.into(), old.into()],
        )?;
        let after = query(&sql, "SELECT COUNT(*) FROM events", vec![])?;
        let gone = before.first().map(|r| int(r, 0)).unwrap_or(0)
            - after.first().map(|r| int(r, 0)).unwrap_or(0);
        if gone > 0 {
            worker::console_log!("messaggi vecchi tolti dal server: {gone}");
        }
        Ok(gone)
    }

    /// [`MESSAGE_LIFETIME_MS`] and [`PRUNE_EVERY_MS`], or, for local tests,
    /// `TRILLO_MESSAGE_LIFETIME_MS` and every time.
    fn message_lifetime(&self) -> (i64, i64) {
        match self
            .env
            .var("TRILLO_MESSAGE_LIFETIME_MS")
            .ok()
            .and_then(|v| v.to_string().parse().ok())
        {
            Some(ms) => (ms, 0),
            None => (MESSAGE_LIFETIME_MS, PRUNE_EVERY_MS),
        }
    }
}
