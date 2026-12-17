//! How long a shared file stays on the server ("consegna e cancella").
//!
//! The free plan gives the team's database a few GB at most, and files
//! were kept forever. Now a file sent in a chat stays only until every
//! computer of the people in that chat has downloaded it (each computer
//! keeps its own copy, see `trillo_core::files`), and at most
//! [`FILE_LIFETIME_MS`] in any case. A file that is gone can still be had
//! from a colleague's computer: the app asks in the chat and a computer
//! that has it uploads it again for that one device.
//!
//! What has no chat (profile photos, group photos, stickers, files from
//! older versions) stays as before.
//!
//! "Computers" are the devices that said they keep files ([`Team::keep_files`]):
//! the desktop app does, the phone web app does not. A file waits for
//! them only: if somebody in the chat has no such device yet (a phone
//! only, or an older version), the file stays the whole lifetime.

use trillo_protocol::api::{FILE_LIFETIME_MS, RESENT_FILE_LIFETIME_MS};

use super::{ApiError, ApiResult, Caller, Team, int, now_ms, query, text};
use worker::Response;

/// After its last expected download a file waits this long before going,
/// in case that download broke halfway and is tried again.
const GRACE_MS: i64 = 60 * 60 * 1000;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS file_keepers(device_id TEXT PRIMARY KEY, since INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS blob_life(
  blob_id TEXT PRIMARY KEY, chat_id TEXT NOT NULL, expires_at INTEGER NOT NULL,
  early INTEGER NOT NULL, last_fetch INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS blob_life_expires ON blob_life(expires_at);
CREATE TABLE IF NOT EXISTS blob_waiting(
  blob_id TEXT NOT NULL, device_id TEXT NOT NULL, PRIMARY KEY(blob_id, device_id));
CREATE INDEX IF NOT EXISTS blob_waiting_device ON blob_waiting(device_id);
";

/// Who a stored file is for.
pub(super) enum Audience<'a> {
    /// Kept as long as the team exists (photos, stickers, older versions).
    Everyone,
    /// The members of a chat, now and while it is on the server.
    Chat(&'a str),
    /// One device of a member that asked for a file again.
    Device { chat: &'a str, device: &'a str },
}

impl Team {
    /// The calling device keeps a copy of every file it receives.
    pub(super) fn keep_files(&self, caller: &Caller) -> ApiResult<Response> {
        self.sql().exec(
            "INSERT OR IGNORE INTO file_keepers(device_id, since) VALUES (?, ?)",
            vec![caller.device.clone().into(), now_ms().into()],
        )?;
        Ok(Response::empty()?)
    }

    /// Reads `?chat=` and `?for=` of an upload.
    pub(super) fn audience_of<'a>(
        &self,
        caller: &Caller,
        chat: Option<&'a str>,
        device: Option<&'a str>,
    ) -> ApiResult<Audience<'a>> {
        let Some(chat) = chat else {
            return Ok(Audience::Everyone);
        };
        if !self.current_members(chat)?.contains(&caller.user) {
            return Err(ApiError(403, "non fai parte di questa chat"));
        }
        Ok(match device {
            None => Audience::Chat(chat),
            Some(device) => Audience::Device { chat, device },
        })
    }

    /// Notes how long a new file stays and who it waits for.
    pub(super) fn start_life(
        &self,
        caller: &Caller,
        blob: &str,
        audience: &Audience,
    ) -> ApiResult<()> {
        let now = now_ms();
        match *audience {
            Audience::Everyone => Ok(()),
            Audience::Device { chat, device } => {
                self.set_life(blob, chat, now + RESENT_FILE_LIFETIME_MS, true)?;
                self.wait_for(blob, &[device.to_string()])
            }
            Audience::Chat(chat) => self.share(caller, blob, chat),
        }
    }

    /// A file already on the server goes to one more chat (a forward):
    /// it waits for that chat's computers too, the full lifetime again.
    pub(super) fn share(&self, caller: &Caller, blob: &str, chat: &str) -> ApiResult<()> {
        let (devices, everybody_keeps) = self.keepers_of(chat, &caller.device)?;
        let sql = self.sql();
        let known = query(
            &sql,
            "SELECT early FROM blob_life WHERE blob_id = ?",
            vec![blob.into()],
        )?;
        let early = everybody_keeps && known.first().is_none_or(|r| int(r, 0) == 1);
        self.set_life(blob, chat, now_ms() + FILE_LIFETIME_MS, early)?;
        self.wait_for(blob, &devices)
    }

    /// `POST /api/v1/blobs/{id}/share?chat=`: 404 when the file is gone,
    /// and the app uploads it again.
    pub(super) fn share_blob(
        &self,
        caller: &Caller,
        blob: &str,
        chat: &str,
    ) -> ApiResult<Response> {
        if !self.current_members(chat)?.contains(&caller.user) {
            return Err(ApiError(403, "non fai parte di questa chat"));
        }
        let sql = self.sql();
        let exists = query(&sql, "SELECT 1 FROM blobs WHERE id = ?", vec![blob.into()])?;
        if exists.is_empty() {
            return Err(ApiError(404, "file inesistente"));
        }
        let permanent = query(
            &sql,
            "SELECT 1 FROM blob_life WHERE blob_id = ?",
            vec![blob.into()],
        )?
        .is_empty();
        // A file kept for everyone stays that way.
        if !permanent {
            self.share(caller, blob, chat)?;
        }
        Ok(Response::empty()?)
    }

    /// The device downloading a file has it now.
    pub(super) fn fetched(&self, caller: &Caller, blob: &str) -> ApiResult<()> {
        let sql = self.sql();
        sql.exec(
            "DELETE FROM blob_waiting WHERE blob_id = ? AND device_id = ?",
            vec![blob.into(), caller.device.clone().into()],
        )?;
        sql.exec(
            "UPDATE blob_life SET last_fetch = ? WHERE blob_id = ?",
            vec![now_ms().into(), blob.into()],
        )?;
        Ok(())
    }

    /// A device signed out waits for nothing any more.
    pub(super) fn forget_keeper(&self, device: &str) -> ApiResult<()> {
        let sql = self.sql();
        for table in ["file_keepers", "blob_waiting"] {
            sql.exec(
                &format!("DELETE FROM {table} WHERE device_id = ?"),
                vec![device.into()],
            )?;
        }
        Ok(())
    }

    /// Takes away the files whose time is up: past their lifetime, or
    /// downloaded by every computer they waited for.
    pub(super) fn sweep_files(&self) -> ApiResult<()> {
        let sql = self.sql();
        let now = now_ms();
        let gone = query(
            &sql,
            "SELECT l.blob_id FROM blob_life l WHERE l.expires_at < ? \
             OR (l.early = 1 AND l.last_fetch > 0 AND l.last_fetch < ? \
                 AND NOT EXISTS (SELECT 1 FROM blob_waiting w WHERE w.blob_id = l.blob_id))",
            vec![now.into(), (now - self.grace_ms()).into()],
        )?;
        for row in &gone {
            let blob = text(row, 0);
            for (table, column) in [
                ("blob_chunks", "blob_id"),
                ("blobs", "id"),
                ("blob_waiting", "blob_id"),
                ("blob_life", "blob_id"),
            ] {
                sql.exec(
                    &format!("DELETE FROM {table} WHERE {column} = ?"),
                    vec![blob.clone().into()],
                )?;
            }
        }
        Ok(())
    }

    /// [`GRACE_MS`], or `TRILLO_FILE_GRACE_MS` when set (local tests).
    fn grace_ms(&self) -> i64 {
        self.env
            .var("TRILLO_FILE_GRACE_MS")
            .ok()
            .and_then(|v| v.to_string().parse().ok())
            .unwrap_or(GRACE_MS)
    }

    fn set_life(&self, blob: &str, chat: &str, expires_at: i64, early: bool) -> ApiResult<()> {
        self.sql().exec(
            "INSERT INTO blob_life(blob_id, chat_id, expires_at, early) VALUES (?, ?, ?, ?) \
             ON CONFLICT(blob_id) DO UPDATE SET expires_at = MAX(expires_at, excluded.expires_at), \
               early = excluded.early",
            vec![
                blob.into(),
                chat.into(),
                expires_at.into(),
                i64::from(early).into(),
            ],
        )?;
        Ok(())
    }

    fn wait_for(&self, blob: &str, devices: &[String]) -> ApiResult<()> {
        let sql = self.sql();
        for device in devices {
            sql.exec(
                "INSERT OR IGNORE INTO blob_waiting(blob_id, device_id) VALUES (?, ?)",
                vec![blob.into(), device.clone().into()],
            )?;
        }
        Ok(())
    }

    /// The computers of a chat's members, but the one sending, and
    /// whether every member has at least one.
    fn keepers_of(&self, chat: &str, sender: &str) -> ApiResult<(Vec<String>, bool)> {
        let sql = self.sql();
        let mut devices = vec![];
        let mut everybody = true;
        for user in self.current_members(chat)? {
            let rows = query(
                &sql,
                "SELECT d.id FROM devices d JOIN file_keepers k ON k.device_id = d.id \
                 WHERE d.user_id = ?",
                vec![user.into()],
            )?;
            if rows.is_empty() {
                everybody = false;
            }
            devices.extend(rows.iter().map(|r| text(r, 0)).filter(|d| d != sender));
        }
        Ok((devices, everybody))
    }
}
