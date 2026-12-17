//! The local archive of one device: account, colleagues, chats, messages.
//!
//! Messages are kept decrypted here, so the file lives in the user's private
//! folder (MLS cannot decrypt a message twice, so this is the only copy).

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use trillo_protocol::{
    Presence,
    api::{ChatId, ChatKind, UserId, UserInfo},
};

use crate::calendar::CalendarEvent;
use crate::content::{Body, Content, MessageId};

pub type StoreResult<T> = Result<T, rusqlite::Error>;

/// What the team chat is called everywhere.
pub const TEAM_TITLE: &str = "Team";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS account (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  server TEXT NOT NULL, user_id TEXT NOT NULL, device_id TEXT NOT NULL,
  token TEXT NOT NULL, cursor INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, presence TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT '', avatar TEXT, devices TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS chats (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL, last_at INTEGER NOT NULL,
  last_preview TEXT NOT NULL DEFAULT '', unread INTEGER NOT NULL DEFAULT 0,
  trillo INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0,
  muted INTEGER NOT NULL DEFAULT 0, active INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS chat_members (
  chat_id TEXT NOT NULL, user_id TEXT NOT NULL, PRIMARY KEY (chat_id, user_id)
);
CREATE TABLE IF NOT EXISTS messages (
  chat_id TEXT NOT NULL, id TEXT NOT NULL, seq INTEGER NOT NULL,
  sender TEXT NOT NULL, at INTEGER NOT NULL, body TEXT NOT NULL,
  edited INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (chat_id, id)
);
CREATE INDEX IF NOT EXISTS messages_by_seq ON messages (chat_id, seq);
CREATE TABLE IF NOT EXISTS reactions (
  chat_id TEXT NOT NULL, target TEXT NOT NULL, user_id TEXT NOT NULL, emoji TEXT NOT NULL,
  PRIMARY KEY (chat_id, target, user_id, emoji)
);
CREATE TABLE IF NOT EXISTS votes (
  chat_id TEXT NOT NULL, poll TEXT NOT NULL, user_id TEXT NOT NULL, choices TEXT NOT NULL,
  PRIMARY KEY (chat_id, poll, user_id)
);
CREATE TABLE IF NOT EXISTS reads (
  chat_id TEXT NOT NULL, user_id TEXT NOT NULL, up_to_seq INTEGER NOT NULL,
  PRIMARY KEY (chat_id, user_id)
);
CREATE TABLE IF NOT EXISTS notes (key TEXT PRIMARY KEY, value NOT NULL);
CREATE TABLE IF NOT EXISTS chat_flags (
  chat_id TEXT PRIMARY KEY, archived INTEGER NOT NULL DEFAULT 0,
  hidden INTEGER NOT NULL DEFAULT 0, cleared_seq INTEGER NOT NULL DEFAULT 0,
  owner TEXT, gone INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS call_legs (
  chat_id TEXT NOT NULL, call_id TEXT NOT NULL DEFAULT '', user_id TEXT NOT NULL,
  joined INTEGER NOT NULL, left_at INTEGER NOT NULL,
  PRIMARY KEY (chat_id, call_id, user_id, joined)
);
CREATE TABLE IF NOT EXISTS files (
  blob TEXT PRIMARY KEY, chat_id TEXT NOT NULL, sender TEXT NOT NULL,
  at INTEGER NOT NULL, file TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS file_moves (blob TEXT PRIMARY KEY, again TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS file_asks (
  blob TEXT PRIMARY KEY, at INTEGER NOT NULL, times INTEGER NOT NULL
);
";

/// The note that remembers someone's last trillo in a chat.
fn trillo_key(chat: &str, sender: &str) -> String {
    format!("trillo:{chat}:{sender}")
}

/// The note that remembers a message deleted for me.
fn hidden_key(chat: &str, id: &str) -> String {
    format!("hidden:{chat}:{id}")
}

/// The note that remembers that someone left a group on their own.
fn left_key(chat: &str, user: &str) -> String {
    format!("left:{chat}:{user}")
}

/// The account of this device on its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub server: String,
    pub user_id: UserId,
    pub device_id: String,
    pub token: String,
}

/// A colleague.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub name: String,
    pub presence: Presence,
    pub status: String,
    pub avatar: Option<String>,
    pub devices: Vec<String>,
}

/// One row of the chat list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSummary {
    pub id: ChatId,
    pub kind: ChatKind,
    /// The group name, or the other person's name for a direct chat.
    pub title: String,
    pub members: Vec<UserId>,
    pub last_at: i64,
    pub last_preview: String,
    pub unread: u32,
    /// An unread trillo is waiting.
    pub trillo: bool,
    /// When I (from any of my devices) last sent a trillo here, in
    /// milliseconds since the epoch: the next one waits a minute from it.
    pub my_trillo_at: Option<i64>,
    pub pinned: bool,
    pub muted: bool,
    /// False once this device left or was removed.
    pub active: bool,
    /// Set aside by me: it shows under "Archiviate" until news arrives.
    pub archived: bool,
    /// Deleted for me: out of the list until a newer message arrives.
    pub hidden: bool,
    /// Who created it, when the server said.
    pub owner: Option<UserId>,
    /// Deleted for everyone by the person who created it.
    pub gone: bool,
}

/// A message as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub chat_id: ChatId,
    pub content: Content,
    pub seq: u64,
    pub sender: UserId,
    pub at: i64,
    pub edited: bool,
    pub deleted: bool,
    /// Emoji and who reacted with it.
    pub reactions: Vec<(String, Vec<UserId>)>,
    /// For polls: votes per option, and my own choice.
    pub tally: Option<PollTally>,
    /// For events: the current details, answers and whether it is off.
    pub event: Option<CalendarEvent>,
}

/// A call somebody started in a chat (see [`Store::calls`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRecord {
    pub chat_id: ChatId,
    /// The id of the message that announced it.
    pub id: MessageId,
    pub sender: UserId,
    pub at: i64,
    pub video: bool,
    /// Who was in it, from what their devices told when they left
    /// ([`Body::CallLeft`]), the first to join first. Empty for a call
    /// still going on, or from before devices told.
    pub people: Vec<UserId>,
    /// When the last one left (0: nobody has told yet).
    pub until: i64,
    /// When the latest of those still in it got in (0: nobody is in it, as
    /// far as their devices told).
    pub open_since: i64,
}

/// A call nobody has left after this long is taken as over: a device that
/// crashed in it never tells.
const CALL_STALE_MS: i64 = 4 * 3600 * 1000;
/// A call nobody has told about yet is going on for this long: the time
/// for whoever started it to get in.
const CALL_NEW_MS: i64 = 2 * 60 * 1000;

/// How a call went, as seen by one person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallOutcome {
    /// Nobody has told yet: going on, or from before devices told.
    Unknown,
    /// I was in it with somebody else.
    Answered,
    /// Somebody called and I was not there.
    Missed,
    /// I called and nobody came.
    NoAnswer,
}

impl CallRecord {
    pub fn outcome(&self, me: &str) -> CallOutcome {
        if self.people.is_empty() {
            CallOutcome::Unknown
        } else if !self.people.iter().any(|p| p == me) {
            CallOutcome::Missed
        } else if self.people.iter().all(|p| p == me) {
            CallOutcome::NoAnswer
        } else {
            CallOutcome::Answered
        }
    }

    /// Whether somebody is still in it at `now_ms`, so it can be joined.
    pub fn is_live(&self, now_ms: i64) -> bool {
        if self.open_since > 0 {
            now_ms - self.open_since < CALL_STALE_MS
        } else {
            self.people.is_empty() && now_ms - self.at < CALL_NEW_MS
        }
    }

    /// How long it went on, in milliseconds (0: unknown or nobody answered).
    pub fn duration_ms(&self) -> i64 {
        if self.people.len() < 2 {
            0
        } else {
            (self.until - self.at).max(0)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PollTally {
    pub counts: Vec<u32>,
    pub voters: u32,
    pub mine: Vec<u16>,
    /// Who has voted (user ids), to show their faces once I have voted too.
    pub who: Vec<String>,
}

/// A row of `SELECT chat_id, id, seq, sender, at, body, edited, deleted`.
fn message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    let body: String = r.get(5)?;
    Ok(Message {
        chat_id: r.get(0)?,
        content: serde_json::from_str(&body).unwrap_or(Content {
            id: r.get(1)?,
            body: Body::Unsupported,
        }),
        seq: r.get::<_, i64>(2)? as u64,
        sender: r.get(3)?,
        at: r.get(4)?,
        edited: r.get::<_, i64>(6)? != 0,
        deleted: r.get::<_, i64>(7)? != 0,
        reactions: vec![],
        tally: None,
        event: None,
    })
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> StoreResult<Self> {
        Self::from_connection(Connection::open(path)?)
    }

    pub fn in_memory() -> StoreResult<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(db: Connection) -> StoreResult<Self> {
        // A browser's private storage keeps one file per archive: no WAL.
        #[cfg(not(target_arch = "wasm32"))]
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(crate::calendar::SCHEMA)?;
        Ok(Self { db })
    }

    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }

    // ---- notes -----------------------------------------------------------
    // Small things this device must remember across restarts.

    pub fn note(&self, key: &str) -> StoreResult<Option<Vec<u8>>> {
        self.db
            .query_row("SELECT value FROM notes WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub(crate) fn note_number(&self, key: &str) -> StoreResult<Option<i64>> {
        self.db
            .query_row("SELECT value FROM notes WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn set_note(&self, key: &str, value: &[u8]) -> StoreResult<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO notes (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn clear_note(&self, key: &str) -> StoreResult<()> {
        self.db.execute("DELETE FROM notes WHERE key = ?1", [key])?;
        Ok(())
    }

    /// When `sender` last sent a trillo in `chat`, if ever.
    pub fn last_trillo_at(&self, chat: &str, sender: &str) -> StoreResult<Option<i64>> {
        self.note_number(&trillo_key(chat, sender))
    }

    // ---- account ---------------------------------------------------------

    pub fn account(&self) -> StoreResult<Option<Account>> {
        self.db
            .query_row(
                "SELECT server, user_id, device_id, token FROM account WHERE id = 1",
                [],
                |r| {
                    Ok(Account {
                        server: r.get(0)?,
                        user_id: r.get(1)?,
                        device_id: r.get(2)?,
                        token: r.get(3)?,
                    })
                },
            )
            .optional()
    }

    pub fn save_account(&self, a: &Account) -> StoreResult<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO account (id, server, user_id, device_id, token, cursor) \
             VALUES (1, ?1, ?2, ?3, ?4, 0)",
            params![a.server, a.user_id, a.device_id, a.token],
        )?;
        Ok(())
    }

    /// The last server event already handled.
    pub fn cursor(&self) -> StoreResult<u64> {
        Ok(self
            .db
            .query_row("SELECT cursor FROM account WHERE id = 1", [], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .unwrap_or(0) as u64)
    }

    pub fn set_cursor(&self, seq: u64) -> StoreResult<()> {
        self.db
            .execute("UPDATE account SET cursor = ?1 WHERE id = 1", [seq as i64])?;
        Ok(())
    }

    // ---- colleagues ------------------------------------------------------

    pub fn save_user(&self, u: &UserInfo) -> StoreResult<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO users (id, name, presence, status, avatar, devices) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                u.user_id,
                u.display_name,
                presence_name(u.presence),
                u.status_text,
                u.avatar,
                serde_json::to_string(&u.devices).unwrap_or_default(),
            ],
        )?;
        Ok(())
    }

    pub fn users(&self) -> StoreResult<Vec<User>> {
        let mut stmt = self.db.prepare(
            "SELECT id, name, presence, status, avatar, devices FROM users ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], user_row)?;
        rows.collect()
    }

    pub fn user(&self, id: &str) -> StoreResult<Option<User>> {
        self.db
            .query_row(
                "SELECT id, name, presence, status, avatar, devices FROM users WHERE id = ?1",
                [id],
                user_row,
            )
            .optional()
    }

    pub fn user_name(&self, id: &str) -> String {
        self.user(id)
            .ok()
            .flatten()
            .map(|u| u.name)
            .unwrap_or_else(|| "Collega".into())
    }

    // ---- chats -----------------------------------------------------------

    pub fn save_chat(&self, id: &str, kind: ChatKind, at: i64) -> StoreResult<()> {
        self.db.execute(
            "INSERT INTO chats (id, kind, created_at, last_at) VALUES (?1, ?2, ?3, ?3) \
             ON CONFLICT(id) DO UPDATE SET active = 1",
            params![id, kind_name(kind), at],
        )?;
        Ok(())
    }

    pub fn set_members(&self, chat: &str, members: &[UserId]) -> StoreResult<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM chat_members WHERE chat_id = ?1", [chat])?;
        for m in members {
            tx.execute(
                "INSERT OR IGNORE INTO chat_members (chat_id, user_id) VALUES (?1, ?2)",
                [chat, m.as_str()],
            )?;
        }
        tx.commit()
    }

    pub fn set_title(&self, chat: &str, title: &str) -> StoreResult<()> {
        self.db
            .execute("UPDATE chats SET title = ?2 WHERE id = ?1", [chat, title])?;
        Ok(())
    }

    pub fn set_active(&self, chat: &str, active: bool) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chats SET active = ?2 WHERE id = ?1",
            params![chat, active as i64],
        )?;
        Ok(())
    }

    pub fn set_pinned(&self, chat: &str, pinned: bool) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chats SET pinned = ?2 WHERE id = ?1",
            params![chat, pinned as i64],
        )?;
        Ok(())
    }

    pub fn set_muted(&self, chat: &str, muted: bool) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chats SET muted = ?2 WHERE id = ?1",
            params![chat, muted as i64],
        )?;
        Ok(())
    }

    fn flag(&self, chat: &str, column: &str, value: i64) -> StoreResult<()> {
        // The column names come from this file only.
        self.db.execute(
            &format!(
                "INSERT INTO chat_flags (chat_id, {column}) VALUES (?1, ?2) \
                 ON CONFLICT (chat_id) DO UPDATE SET {column} = excluded.{column}"
            ),
            params![chat, value],
        )?;
        Ok(())
    }

    pub fn set_archived(&self, chat: &str, archived: bool) -> StoreResult<()> {
        self.flag(chat, "archived", archived as i64)
    }

    pub fn set_hidden(&self, chat: &str, hidden: bool) -> StoreResult<()> {
        self.flag(chat, "hidden", hidden as i64)
    }

    /// The group was deleted for everyone.
    pub fn set_gone(&self, chat: &str) -> StoreResult<()> {
        self.flag(chat, "gone", 1)
    }

    pub fn set_owner(&self, chat: &str, owner: &str) -> StoreResult<()> {
        self.db.execute(
            "INSERT INTO chat_flags (chat_id, owner) VALUES (?1, ?2) \
             ON CONFLICT (chat_id) DO UPDATE SET owner = excluded.owner",
            params![chat, owner],
        )?;
        Ok(())
    }

    /// Up to which event a chat was cleared: older messages stay out.
    pub fn cleared_seq(&self, chat: &str) -> StoreResult<u64> {
        Ok(self
            .db
            .query_row(
                "SELECT cleared_seq FROM chat_flags WHERE chat_id = ?1",
                [chat],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            .max(0) as u64)
    }

    /// Deletes what this device holds of a chat up to an event (all of it
    /// with `u64::MAX`): messages, reactions, votes, read marks, meetings.
    /// The chat itself stays, empty, so that it can come back.
    pub fn clear_chat(&self, chat: &str, through: u64) -> StoreResult<()> {
        let through = through.min(i64::MAX as u64) as i64;
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM messages WHERE chat_id = ?1 AND seq <= ?2",
            params![chat, through],
        )?;
        tx.execute(
            "DELETE FROM reactions WHERE chat_id = ?1 AND target NOT IN \
             (SELECT id FROM messages WHERE chat_id = ?1)",
            [chat],
        )?;
        tx.execute(
            "DELETE FROM votes WHERE chat_id = ?1 AND poll NOT IN \
             (SELECT id FROM messages WHERE chat_id = ?1)",
            [chat],
        )?;
        tx.execute(
            "DELETE FROM reads WHERE chat_id = ?1 AND up_to_seq <= ?2",
            params![chat, through],
        )?;
        tx.execute(
            "DELETE FROM events WHERE chat_id = ?1 AND id NOT IN \
             (SELECT id FROM messages WHERE chat_id = ?1)",
            [chat],
        )?;
        tx.execute(
            "DELETE FROM rsvps WHERE chat_id = ?1 AND event NOT IN \
             (SELECT id FROM events WHERE chat_id = ?1)",
            [chat],
        )?;
        tx.execute(
            "DELETE FROM notes WHERE key LIKE 'trillo:' || ?1 || ':%'",
            [chat],
        )?;
        tx.execute(
            "UPDATE chats SET unread = 0, trillo = 0, last_preview = '' WHERE id = ?1",
            [chat],
        )?;
        tx.execute(
            "INSERT INTO chat_flags (chat_id, cleared_seq) VALUES (?1, ?2) \
             ON CONFLICT (chat_id) DO UPDATE SET cleared_seq = MAX(cleared_seq, excluded.cleared_seq)",
            params![chat, through],
        )?;
        tx.commit()
    }

    /// Someone left a group on their own (not removed by somebody).
    pub fn note_left(&self, chat: &str, user: &str, seq: u64) -> StoreResult<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO notes (key, value) VALUES (?1, ?2)",
            params![left_key(chat, user), seq as i64],
        )?;
        Ok(())
    }

    pub fn has_left(&self, chat: &str, user: &str) -> StoreResult<bool> {
        Ok(self.note_number(&left_key(chat, user))?.is_some())
    }

    pub fn forget_left(&self, chat: &str, user: &str) -> StoreResult<()> {
        self.clear_note(&left_key(chat, user))
    }

    /// Clears the unread counter and the trillo mark.
    pub fn mark_read(&self, chat: &str) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chats SET unread = 0, trillo = 0 WHERE id = ?1",
            [chat],
        )?;
        Ok(())
    }

    pub fn chats(&self, me: &str) -> StoreResult<Vec<ChatSummary>> {
        let mut stmt = self.db.prepare(
            "SELECT id, kind, title, last_at, last_preview, unread, trillo, pinned, muted, active, \
             (SELECT value FROM notes WHERE key = 'trillo:' || chats.id || ':' || ?1), \
             COALESCE(f.archived, 0), COALESCE(f.hidden, 0), f.owner, COALESCE(f.gone, 0) \
             FROM chats LEFT JOIN chat_flags f ON f.chat_id = chats.id \
             ORDER BY pinned DESC, trillo DESC, last_at DESC",
        )?;
        let rows: Vec<ChatSummary> = stmt
            .query_map([me], |r| {
                Ok(ChatSummary {
                    id: r.get(0)?,
                    kind: kind_from(&r.get::<_, String>(1)?),
                    title: r.get(2)?,
                    members: vec![],
                    last_at: r.get(3)?,
                    last_preview: r.get(4)?,
                    unread: r.get::<_, i64>(5)? as u32,
                    trillo: r.get::<_, i64>(6)? != 0,
                    pinned: r.get::<_, i64>(7)? != 0,
                    muted: r.get::<_, i64>(8)? != 0,
                    active: r.get::<_, i64>(9)? != 0,
                    my_trillo_at: r.get(10)?,
                    archived: r.get::<_, i64>(11)? != 0,
                    hidden: r.get::<_, i64>(12)? != 0,
                    owner: r.get(13)?,
                    gone: r.get::<_, i64>(14)? != 0,
                })
            })?
            .collect::<StoreResult<_>>()?;
        rows.into_iter()
            .map(|mut c| {
                c.members = self.members(&c.id)?;
                if c.kind == ChatKind::Team {
                    c.title = TEAM_TITLE.into();
                } else if c.kind == ChatKind::Direct || c.title.is_empty() {
                    let others: Vec<String> = c
                        .members
                        .iter()
                        .filter(|m| m.as_str() != me)
                        .map(|m| self.user_name(m))
                        .collect();
                    if c.kind == ChatKind::Direct || !others.is_empty() {
                        c.title = if others.is_empty() {
                            "Solo tu".into()
                        } else {
                            others.join(", ")
                        };
                    }
                }
                Ok(c)
            })
            .collect()
    }

    pub fn chat(&self, me: &str, id: &str) -> StoreResult<Option<ChatSummary>> {
        Ok(self.chats(me)?.into_iter().find(|c| c.id == id))
    }

    pub fn members(&self, chat: &str) -> StoreResult<Vec<UserId>> {
        let mut stmt = self
            .db
            .prepare("SELECT user_id FROM chat_members WHERE chat_id = ?1 ORDER BY user_id")?;
        let rows = stmt.query_map([chat], |r| r.get(0))?;
        rows.collect()
    }

    /// After an edit or a delete, the chat list shows the new text when the
    /// message changed is the newest one.
    fn preview_if_latest(&self, chat: &str, target: &str, preview: &str) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chats SET last_preview = ?3 WHERE id = ?1 AND ?2 = \
             (SELECT id FROM messages WHERE chat_id = ?1 ORDER BY seq DESC LIMIT 1)",
            [chat, target, preview],
        )?;
        Ok(())
    }

    /// "Elimina per me" on one message: it leaves this device with its
    /// reactions and votes, and a note keeps it from coming back (from a
    /// replay or from the history handed to a new device).
    pub fn hide_message(&self, chat: &str, id: &str) -> StoreResult<()> {
        let latest: Option<String> = self
            .db
            .query_row(
                "SELECT id FROM messages WHERE chat_id = ?1 ORDER BY seq DESC, at DESC LIMIT 1",
                [chat],
                |r| r.get(0),
            )
            .optional()?;
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO notes (key, value) VALUES (?1, 1)",
            [hidden_key(chat, id)],
        )?;
        tx.execute(
            "DELETE FROM messages WHERE chat_id = ?1 AND id = ?2",
            [chat, id],
        )?;
        tx.execute(
            "DELETE FROM reactions WHERE chat_id = ?1 AND target = ?2",
            [chat, id],
        )?;
        tx.execute(
            "DELETE FROM votes WHERE chat_id = ?1 AND poll = ?2",
            [chat, id],
        )?;
        tx.commit()?;
        // The list says what came last: only if that was this message.
        if latest.as_deref() == Some(id) {
            self.refresh_preview(chat)?;
        }
        Ok(())
    }

    /// Whether this message was deleted for me.
    fn is_hidden(&self, chat: &str, id: &str) -> StoreResult<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM notes WHERE key = ?1",
                [hidden_key(chat, id)],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The chat list shows the newest message still here.
    fn refresh_preview(&self, chat: &str) -> StoreResult<()> {
        let latest: Option<(String, bool)> = self
            .db
            .query_row(
                "SELECT body, deleted FROM messages WHERE chat_id = ?1 \
                 ORDER BY seq DESC, at DESC LIMIT 1",
                [chat],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()?;
        let preview = match latest {
            None => String::new(),
            Some((_, true)) => "Messaggio eliminato".to_string(),
            Some((body, false)) => serde_json::from_str::<Content>(&body)
                .map(|c| c.preview())
                .unwrap_or_default(),
        };
        self.db.execute(
            "UPDATE chats SET last_preview = ?2 WHERE id = ?1",
            params![chat, preview],
        )?;
        Ok(())
    }

    /// The name a group was given (empty if none), before any fallback.
    pub fn raw_title(&self, chat: &str) -> StoreResult<String> {
        Ok(self
            .db
            .query_row("SELECT title FROM chats WHERE id = ?1", [chat], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or_default())
    }

    /// The team chat (everybody on the server), once this device is in it.
    pub fn team_chat(&self) -> StoreResult<Option<ChatId>> {
        self.db
            .query_row(
                "SELECT id FROM chats WHERE kind = 'team' AND active = 1 LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
    }

    /// The kind of a chat this device knows.
    pub fn chat_kind(&self, chat: &str) -> StoreResult<Option<ChatKind>> {
        self.db
            .query_row("SELECT kind FROM chats WHERE id = ?1", [chat], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map(|k| k.map(|k| kind_from(&k)))
    }

    /// The direct chat with this colleague, if there is one.
    pub fn direct_chat_with(&self, me: &str, other: &str) -> StoreResult<Option<ChatId>> {
        self.db
            .query_row(
                "SELECT c.id FROM chats c WHERE c.kind = 'direct' AND c.active = 1 \
                 AND EXISTS (SELECT 1 FROM chat_members m WHERE m.chat_id = c.id AND m.user_id = ?1) \
                 AND EXISTS (SELECT 1 FROM chat_members m WHERE m.chat_id = c.id AND m.user_id = ?2) \
                 AND (SELECT COUNT(*) FROM chat_members m WHERE m.chat_id = c.id) = 2",
                [me, other],
                |r| r.get(0),
            )
            .optional()
    }

    // ---- messages --------------------------------------------------------

    /// Stores a message and applies its effect. `mine` is true for messages
    /// this device sent. Returns true if a new bubble appeared.
    pub fn apply(
        &self,
        chat: &str,
        content: &Content,
        seq: u64,
        sender: &str,
        at: i64,
        mine: bool,
    ) -> StoreResult<bool> {
        match &content.body {
            Body::Reaction { target, emoji } => {
                let removed = self.db.execute(
                    "DELETE FROM reactions WHERE chat_id = ?1 AND target = ?2 AND user_id = ?3 AND emoji = ?4",
                    [chat, target, sender, emoji],
                )?;
                if removed == 0 {
                    self.db.execute(
                        "INSERT INTO reactions (chat_id, target, user_id, emoji) VALUES (?1, ?2, ?3, ?4)",
                        [chat, target, sender, emoji],
                    )?;
                }
                Ok(false)
            }
            Body::Vote { poll, choices } => {
                self.db.execute(
                    "INSERT OR REPLACE INTO votes (chat_id, poll, user_id, choices) VALUES (?1, ?2, ?3, ?4)",
                    [chat, poll, sender, &serde_json::to_string(choices).unwrap_or_default()],
                )?;
                Ok(false)
            }
            Body::Edit { target, text } => {
                if let Some(mut original) = self.message_content(chat, target, sender)?
                    && let Body::Text {
                        text: old, link, ..
                    } = &mut original.body
                {
                    *old = text.clone();
                    // A preview stays only while its link is still there.
                    if link
                        .as_ref()
                        .is_some_and(|l| !crate::links::find(text).iter().any(|f| f.url == l.url))
                    {
                        *link = None;
                    }
                    self.db.execute(
                        "UPDATE messages SET body = ?3, edited = 1 WHERE chat_id = ?1 AND id = ?2",
                        [
                            chat,
                            target,
                            &serde_json::to_string(&original).unwrap_or_default(),
                        ],
                    )?;
                    self.preview_if_latest(chat, target, text)?;
                }
                Ok(false)
            }
            Body::Delete { target } => {
                // Only what a person wrote or sent can be withdrawn: a
                // meeting is called off, a trillo or a call stay what they
                // were.
                let withdrawn =
                    self.message_content(chat, target, sender)?
                        .is_some_and(|original| {
                            matches!(
                                original.body,
                                Body::Text { .. }
                                    | Body::File { .. }
                                    | Body::Voice { .. }
                                    | Body::Sticker { .. }
                                    | Body::Poll { .. }
                                    | Body::Unsupported
                            )
                        });
                if !withdrawn {
                    return Ok(false);
                }
                // Gone for everyone: nothing of it stays on this device
                // either, only an empty line that keeps its place.
                let blank = Content {
                    id: target.clone(),
                    body: Body::Text {
                        text: String::new(),
                        reply_to: None,
                        forwarded_from: None,
                        link: None,
                    },
                };
                self.db.execute(
                    "UPDATE messages SET deleted = 1, body = ?4 \
                     WHERE chat_id = ?1 AND id = ?2 AND sender = ?3",
                    [
                        chat,
                        target,
                        sender,
                        &serde_json::to_string(&blank).unwrap_or_default(),
                    ],
                )?;
                self.db.execute(
                    "DELETE FROM reactions WHERE chat_id = ?1 AND target = ?2",
                    [chat, target],
                )?;
                self.db.execute(
                    "DELETE FROM votes WHERE chat_id = ?1 AND poll = ?2",
                    [chat, target],
                )?;
                self.preview_if_latest(chat, target, "Messaggio eliminato")?;
                Ok(false)
            }
            Body::Event(info) if !crate::calendar::valid(info) => Ok(false),
            Body::EventUpdate { event, info } => {
                if self.update_event(chat, event, sender, info)? {
                    let original = Content {
                        id: event.clone(),
                        body: Body::Event(info.clone()),
                    };
                    self.db.execute(
                        "UPDATE messages SET body = ?3, edited = 1 WHERE chat_id = ?1 AND id = ?2",
                        [
                            chat,
                            event,
                            &serde_json::to_string(&original).unwrap_or_default(),
                        ],
                    )?;
                    self.calendar_news(chat, at, &content.preview(), mine)?;
                }
                Ok(false)
            }
            Body::EventCancel { event } => {
                if self.cancel_event(chat, event, sender)? {
                    self.calendar_news(chat, at, &content.preview(), mine)?;
                }
                Ok(false)
            }
            Body::Rsvp { event, answer } => {
                self.save_rsvp(chat, event, sender, *answer)?;
                Ok(false)
            }
            Body::CallLeft {
                joined_ms,
                left_ms,
                call,
            } => {
                // Tied to its call when the calls are listed: the call may
                // not be here yet. Left 0: got in, still there; the leaving
                // that follows (or came first) closes it.
                if *left_ms == 0 || left_ms >= joined_ms {
                    self.db.execute(
                        "INSERT INTO call_legs (chat_id, call_id, user_id, joined, left_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5) \
                         ON CONFLICT(chat_id, call_id, user_id, joined) \
                         DO UPDATE SET left_at = MAX(left_at, excluded.left_at)",
                        params![
                            chat,
                            call.as_deref().unwrap_or(""),
                            sender,
                            joined_ms,
                            left_ms
                        ],
                    )?;
                }
                Ok(false)
            }
            // Between devices, about files: never a bubble.
            Body::FileWanted { .. } => Ok(false),
            Body::FileAgain { blob, again } => {
                self.db.execute(
                    "INSERT OR REPLACE INTO file_moves (blob, again) VALUES (?1, ?2)",
                    [blob, again],
                )?;
                Ok(false)
            }
            Body::Read { up_to } => {
                if let Some(seq) = self.seq_of(chat, up_to)? {
                    self.db.execute(
                        "INSERT INTO reads (chat_id, user_id, up_to_seq) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(chat_id, user_id) DO UPDATE SET up_to_seq = MAX(up_to_seq, ?3)",
                        params![chat, sender, seq as i64],
                    )?;
                }
                Ok(false)
            }
            _ => {
                // A first title (the chat was just created, or this device
                // was just added) or the same one again is not news.
                if let Body::ChatMeta { title, .. } = &content.body {
                    let current = self.raw_title(chat)?;
                    if current.is_empty() || &current == title {
                        self.set_title(chat, title)?;
                        return Ok(false);
                    }
                }
                if seq <= self.cleared_seq(chat)? || self.is_hidden(chat, &content.id)? {
                    // Deleted for me already.
                    return Ok(false);
                }
                let inserted = self.db.execute(
                    "INSERT OR IGNORE INTO messages (chat_id, id, seq, sender, at, body) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        chat,
                        content.id,
                        seq as i64,
                        sender,
                        at,
                        serde_json::to_string(content).unwrap_or_default()
                    ],
                )?;
                if inserted == 0 {
                    return Ok(false);
                }
                if let Body::ChatMeta { title, .. } = &content.body {
                    self.set_title(chat, title)?;
                }
                if let Body::Event(info) = &content.body {
                    self.save_event(chat, &content.id, sender, info)?;
                }
                if matches!(content.body, Body::Trillo) {
                    self.db.execute(
                        "INSERT INTO notes (key, value) VALUES (?1, ?2) \
                         ON CONFLICT (key) DO UPDATE SET value = MAX(value, excluded.value)",
                        params![trillo_key(chat, sender), at],
                    )?;
                }
                let trillo = matches!(content.body, Body::Trillo) && !mine;
                self.db.execute(
                    "UPDATE chats SET last_at = MAX(last_at, ?2), last_preview = ?3, \
                     unread = unread + ?4, trillo = MAX(trillo, ?5) WHERE id = ?1",
                    params![chat, at, content.preview(), (!mine) as i64, trillo as i64],
                )?;
                self.news(chat, mine, trillo)?;
                Ok(true)
            }
        }
    }

    /// A new message: a chat deleted for me comes back, and one I archived
    /// comes out when somebody writes (if silenced, only for a trillo).
    fn news(&self, chat: &str, mine: bool, trillo: bool) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chat_flags SET hidden = 0, \
             archived = CASE WHEN ?2 = 1 THEN archived \
               WHEN ?3 = 1 THEN 0 \
               WHEN (SELECT muted FROM chats WHERE id = ?1) = 1 THEN archived \
               ELSE 0 END \
             WHERE chat_id = ?1",
            params![chat, mine as i64, trillo as i64],
        )?;
        Ok(())
    }

    /// An event in this chat was moved or called off: it goes on top of the
    /// chat list and counts as unread, without a bubble of its own.
    fn calendar_news(&self, chat: &str, at: i64, preview: &str, mine: bool) -> StoreResult<()> {
        self.db.execute(
            "UPDATE chats SET last_at = MAX(last_at, ?2), last_preview = ?3, \
             unread = unread + ?4 WHERE id = ?1",
            params![chat, at, preview, (!mine) as i64],
        )?;
        Ok(())
    }

    /// A system line, such as "Anna ha aggiunto Bruno".
    pub fn system_message(&self, chat: &str, seq: u64, at: i64, text: &str) -> StoreResult<()> {
        let content = Content {
            id: format!("sys-{seq}"),
            body: Body::Text {
                text: text.to_string(),
                reply_to: None,
                forwarded_from: None,
                link: None,
            },
        };
        self.db.execute(
            "INSERT OR IGNORE INTO messages (chat_id, id, seq, sender, at, body) VALUES (?1, ?2, ?3, '', ?4, ?5)",
            params![chat, content.id, seq as i64, at, serde_json::to_string(&content).unwrap_or_default()],
        )?;
        self.db.execute(
            "UPDATE chats SET last_at = MAX(last_at, ?2), last_preview = ?3 WHERE id = ?1",
            params![chat, at, text],
        )?;
        Ok(())
    }

    /// The last `limit` messages of a chat, oldest first, ending before `before_seq`.
    pub fn messages(
        &self,
        chat: &str,
        before_seq: Option<u64>,
        limit: u32,
        me: &str,
    ) -> StoreResult<Vec<Message>> {
        let mut stmt = self.db.prepare(
            "SELECT id, seq, sender, at, body, edited, deleted FROM messages \
             WHERE chat_id = ?1 AND seq < ?2 ORDER BY seq DESC, at DESC LIMIT ?3",
        )?;
        let before = before_seq.map(|s| s as i64).unwrap_or(i64::MAX);
        let mut out: Vec<Message> = stmt
            .query_map(params![chat, before, limit as i64], |r| {
                let body: String = r.get(4)?;
                Ok(Message {
                    chat_id: chat.to_string(),
                    content: serde_json::from_str(&body).unwrap_or(Content {
                        id: r.get(0)?,
                        body: Body::Unsupported,
                    }),
                    seq: r.get::<_, i64>(1)? as u64,
                    sender: r.get(2)?,
                    at: r.get(3)?,
                    edited: r.get::<_, i64>(5)? != 0,
                    deleted: r.get::<_, i64>(6)? != 0,
                    reactions: vec![],
                    tally: None,
                    event: None,
                })
            })?
            .collect::<StoreResult<_>>()?;
        out.reverse();
        for m in &mut out {
            m.reactions = self.reactions(chat, &m.content.id)?;
            match &m.content.body {
                Body::Poll { options, .. } => {
                    m.tally = Some(self.tally(chat, &m.content.id, options.len(), me)?);
                }
                Body::Event(_) => m.event = self.event(chat, &m.content.id)?,
                _ => {}
            }
        }
        Ok(out)
    }

    /// One message of a chat by its id, with its reactions, votes and
    /// event (for the agent server).
    pub fn message(&self, chat: &str, id: &str, me: &str) -> StoreResult<Option<Message>> {
        let found = self
            .db
            .query_row(
                "SELECT chat_id, id, seq, sender, at, body, edited, deleted FROM messages \
                 WHERE chat_id = ?1 AND id = ?2",
                params![chat, id],
                message_row,
            )
            .optional()?;
        found.map(|m| self.complete_message(m, me)).transpose()
    }

    /// The newest messages across `chats`, newest first, sent at or after
    /// `since_ms` and before the message `(at, seq)` when given (to page).
    /// Messages deleted by their sender are left out.
    pub fn recent(
        &self,
        chats: &[String],
        since_ms: i64,
        before: Option<(i64, u64)>,
        limit: u32,
        me: &str,
    ) -> StoreResult<Vec<Message>> {
        if chats.is_empty() {
            return Ok(vec![]);
        }
        let (before_at, before_seq) = before
            .map(|(at, seq)| (at, seq as i64))
            .unwrap_or((i64::MAX, i64::MAX));
        let list = serde_json::to_string(chats).unwrap_or_default();
        let mut stmt = self.db.prepare(
            "SELECT chat_id, id, seq, sender, at, body, edited, deleted FROM messages \
             WHERE chat_id IN (SELECT value FROM json_each(?1)) AND deleted = 0 AND at >= ?2 \
             AND (at < ?3 OR (at = ?3 AND seq < ?4)) \
             ORDER BY at DESC, seq DESC LIMIT ?5",
        )?;
        let rows: Vec<Message> = stmt
            .query_map(
                params![list, since_ms, before_at, before_seq, limit as i64],
                message_row,
            )?
            .collect::<StoreResult<_>>()?;
        rows.into_iter()
            .map(|m| self.complete_message(m, me))
            .collect()
    }

    /// Messages of `chats` whose stored text holds every one of `words`
    /// (case does not matter for plain letters), newest first. The caller
    /// checks the words again on the readable text: this is the coarse
    /// pass that SQLite does.
    pub fn search(
        &self,
        chats: &[String],
        words: &[String],
        limit: u32,
        me: &str,
    ) -> StoreResult<Vec<Message>> {
        if chats.is_empty() {
            return Ok(vec![]);
        }
        let list = serde_json::to_string(chats).unwrap_or_default();
        let mut sql = String::from(
            "SELECT chat_id, id, seq, sender, at, body, edited, deleted FROM messages \
             WHERE chat_id IN (SELECT value FROM json_each(?1)) AND deleted = 0",
        );
        let patterns: Vec<String> = words
            .iter()
            .map(|w| {
                let escaped = w
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                format!("%{escaped}%")
            })
            .collect();
        for i in 0..patterns.len() {
            sql.push_str(&format!(" AND body LIKE ?{} ESCAPE '\\'", i + 3));
        }
        sql.push_str(" ORDER BY at DESC, seq DESC LIMIT ?2");
        let mut stmt = self.db.prepare(&sql)?;
        let mut values: Vec<&dyn rusqlite::ToSql> = vec![&list];
        let limit = limit as i64;
        values.push(&limit);
        for p in &patterns {
            values.push(p);
        }
        let rows: Vec<Message> = stmt
            .query_map(values.as_slice(), message_row)?
            .collect::<StoreResult<_>>()?;
        rows.into_iter()
            .map(|m| self.complete_message(m, me))
            .collect()
    }

    /// Adds reactions, votes and event details to a message read alone.
    fn complete_message(&self, mut m: Message, me: &str) -> StoreResult<Message> {
        let chat = m.chat_id.clone();
        m.reactions = self.reactions(&chat, &m.content.id)?;
        match &m.content.body {
            Body::Poll { options, .. } => {
                m.tally = Some(self.tally(&chat, &m.content.id, options.len(), me)?);
            }
            Body::Event(_) => m.event = self.event(&chat, &m.content.id)?,
            _ => {}
        }
        Ok(m)
    }

    /// Every file shared in a chat and still there, newest first: the
    /// search over the files of a chat reaches past the messages on screen.
    pub fn files(&self, chat: &str) -> StoreResult<Vec<Message>> {
        let mut stmt = self.db.prepare(
            "SELECT id, seq, sender, at, body, edited FROM messages \
             WHERE chat_id = ?1 AND deleted = 0 AND json_extract(body, '$.type') = 'file' \
             ORDER BY seq DESC, at DESC",
        )?;
        let rows = stmt.query_map(params![chat], |r| {
            let body: String = r.get(4)?;
            Ok(Message {
                chat_id: chat.to_string(),
                content: serde_json::from_str(&body).unwrap_or(Content {
                    id: r.get(0)?,
                    body: Body::Unsupported,
                }),
                seq: r.get::<_, i64>(1)? as u64,
                sender: r.get(2)?,
                at: r.get(3)?,
                edited: r.get::<_, i64>(5)? != 0,
                deleted: false,
                reactions: vec![],
                tally: None,
                event: None,
            })
        })?;
        rows.collect()
    }

    /// How many messages of a chat come at or after `seq`: how deep the
    /// screen has to go to show that message.
    pub fn messages_from(&self, chat: &str, seq: u64) -> StoreResult<u32> {
        let n: i64 = self.db.query_row(
            "SELECT COUNT(*) FROM messages WHERE chat_id = ?1 AND seq >= ?2",
            params![chat, seq as i64],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    /// The calls started in the chats I am still in, newest first.
    pub fn calls(&self, limit: u32) -> StoreResult<Vec<CallRecord>> {
        let mut stmt = self.db.prepare(
            "SELECT m.chat_id, m.id, m.sender, m.at, json_extract(m.body, '$.video') \
             FROM messages m JOIN chats c ON c.id = m.chat_id \
             WHERE c.active = 1 AND m.deleted = 0 AND json_extract(m.body, '$.type') = 'call' \
             ORDER BY m.at DESC, m.seq DESC LIMIT ?1",
        )?;
        stmt.query_map(params![limit as i64], |r| {
            Ok(CallRecord {
                chat_id: r.get(0)?,
                id: r.get(1)?,
                sender: r.get(2)?,
                at: r.get(3)?,
                video: r.get::<_, Option<bool>>(4)?.unwrap_or(false),
                people: vec![],
                until: 0,
                open_since: 0,
            })
        })?
        .collect::<StoreResult<Vec<CallRecord>>>()
        .and_then(|mut calls| {
            // A leg names its call, or goes to the latest call announced
            // before it joined (a minute of slack, for clocks): before the
            // next call of that chat, which comes earlier in this list.
            let mut legs = self.db.prepare(
                "SELECT user_id, MIN(joined), MAX(left_at), \
                 MAX(CASE WHEN left_at = 0 THEN joined ELSE 0 END) FROM call_legs \
                 WHERE chat_id = ?1 AND (call_id = ?2 OR (call_id = '' \
                 AND joined + 60000 >= ?3 AND joined + 60000 < ?4)) \
                 GROUP BY user_id ORDER BY MIN(joined)",
            )?;
            let mut next: HashMap<String, i64> = HashMap::new();
            for call in &mut calls {
                let before = next.get(&call.chat_id).copied().unwrap_or(i64::MAX);
                let rows = legs
                    .query_map(params![call.chat_id, call.id, call.at, before], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                        ))
                    })?
                    .collect::<StoreResult<Vec<_>>>()?;
                call.until = rows.iter().map(|(_, left, _)| *left).max().unwrap_or(0);
                call.open_since = rows.iter().map(|(_, _, open)| *open).max().unwrap_or(0);
                call.people = rows.into_iter().map(|(user, _, _)| user).collect();
                next.insert(call.chat_id.clone(), call.at);
            }
            Ok(calls)
        })
    }

    /// How many other members have read up to `seq`.
    pub fn read_by(&self, chat: &str, seq: u64, me: &str) -> StoreResult<u32> {
        self.db.query_row(
            "SELECT COUNT(*) FROM reads WHERE chat_id = ?1 AND up_to_seq >= ?2 AND user_id != ?3",
            params![chat, seq as i64, me],
            |r| r.get::<_, i64>(0).map(|n| n as u32),
        )
    }

    fn reactions(&self, chat: &str, target: &str) -> StoreResult<Vec<(String, Vec<UserId>)>> {
        let mut stmt = self.db.prepare(
            "SELECT emoji, user_id FROM reactions WHERE chat_id = ?1 AND target = ?2 ORDER BY rowid",
        )?;
        let mut out: Vec<(String, Vec<UserId>)> = vec![];
        for row in stmt.query_map([chat, target], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
            let (emoji, user) = row?;
            match out.iter_mut().find(|(e, _)| *e == emoji) {
                Some((_, users)) => users.push(user),
                None => out.push((emoji, vec![user])),
            }
        }
        Ok(out)
    }

    fn tally(&self, chat: &str, poll: &str, options: usize, me: &str) -> StoreResult<PollTally> {
        let mut stmt = self.db.prepare(
            "SELECT user_id, choices FROM votes WHERE chat_id = ?1 AND poll = ?2 ORDER BY rowid",
        )?;
        let mut tally = PollTally {
            counts: vec![0; options],
            ..Default::default()
        };
        for row in stmt.query_map([chat, poll], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (user, choices) = row?;
            let choices: Vec<u16> = serde_json::from_str(&choices).unwrap_or_default();
            if choices.is_empty() {
                continue;
            }
            tally.voters += 1;
            tally.who.push(user.clone());
            for c in &choices {
                if let Some(n) = tally.counts.get_mut(*c as usize) {
                    *n += 1;
                }
            }
            if user == me {
                tally.mine = choices;
            }
        }
        Ok(tally)
    }

    fn message_content(&self, chat: &str, id: &str, sender: &str) -> StoreResult<Option<Content>> {
        Ok(self
            .db
            .query_row(
                "SELECT body FROM messages WHERE chat_id = ?1 AND id = ?2 AND sender = ?3",
                [chat, id, sender],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|b| serde_json::from_str(&b).ok()))
    }

    fn seq_of(&self, chat: &str, id: &MessageId) -> StoreResult<Option<u64>> {
        Ok(self
            .db
            .query_row(
                "SELECT seq FROM messages WHERE chat_id = ?1 AND id = ?2",
                [chat, id.as_str()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(|s| s as u64))
    }
}

fn user_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        name: r.get(1)?,
        presence: presence_from(&r.get::<_, String>(2)?),
        status: r.get(3)?,
        avatar: r.get(4)?,
        devices: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
    })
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
    match s {
        "available" => Presence::Available,
        "busy" => Presence::Busy,
        "do_not_disturb" => Presence::DoNotDisturb,
        "away" => Presence::Away,
        "invisible" => Presence::Invisible,
        _ => Presence::Automatic,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::FileRef;

    fn text(t: &str) -> Content {
        Content::new(Body::Text {
            text: t.into(),
            reply_to: None,
            forwarded_from: None,
            link: None,
        })
    }

    fn user(id: &str, name: &str) -> UserInfo {
        UserInfo {
            user_id: id.into(),
            display_name: name.into(),
            presence: Presence::Busy,
            status_text: "in riunione".into(),
            avatar: None,
            devices: vec!["d1".into()],
        }
    }

    #[test]
    fn calls_are_listed_newest_first_and_only_where_i_still_am() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Direct, 10).unwrap();
        s.save_chat("g1", ChatKind::Group, 10).unwrap();
        s.save_chat("left", ChatKind::Group, 10).unwrap();
        let call = |video| Content::new(Body::Call { video });
        s.apply("c1", &call(false), 1, "anna", 100, false).unwrap();
        s.apply("c1", &text("a dopo"), 2, "anna", 110, false)
            .unwrap();
        s.apply("g1", &call(true), 1, "me", 200, true).unwrap();
        s.apply("left", &call(true), 1, "luca", 300, false).unwrap();
        s.set_active("left", false).unwrap();

        let calls = s.calls(10).unwrap();
        let seen: Vec<_> = calls
            .iter()
            .map(|c| (c.chat_id.as_str(), c.sender.as_str(), c.at, c.video))
            .collect();
        assert_eq!(seen, [("g1", "me", 200, true), ("c1", "anna", 100, false)]);
        assert_eq!(s.calls(1).unwrap().len(), 1);
    }

    #[test]
    fn call_legs_tell_who_was_there_and_for_how_long() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Direct, 10).unwrap();
        let call = || Content::new(Body::Call { video: false });
        let left = |joined_ms, left_ms| {
            Content::new(Body::CallLeft {
                joined_ms,
                left_ms,
                call: None,
            })
        };
        // Anna calls, I answer, we talk ten minutes.
        s.apply("c1", &call(), 1, "anna", 1_000, false).unwrap();
        assert!(
            !s.apply("c1", &left(1_000, 601_000), 2, "anna", 601_000, false)
                .unwrap()
        );
        s.apply("c1", &left(5_000, 600_000), 3, "me", 600_000, true)
            .unwrap();
        // Anna calls again, I am not there.
        s.apply("c1", &call(), 4, "anna", 900_000, false).unwrap();
        s.apply("c1", &left(900_500, 930_000), 5, "anna", 930_000, false)
            .unwrap();
        // I call, nobody comes.
        s.apply("c1", &call(), 6, "me", 990_000, true).unwrap();
        s.apply("c1", &left(990_000, 1_020_000), 7, "me", 1_020_000, true)
            .unwrap();
        // A call going on.
        s.apply("c1", &call(), 8, "anna", 2_000_000, false).unwrap();

        let calls = s.calls(10).unwrap();
        let outcomes: Vec<_> = calls
            .iter()
            .map(|c| (c.outcome("me"), c.duration_ms()))
            .collect();
        assert_eq!(
            outcomes,
            [
                (CallOutcome::Unknown, 0),
                (CallOutcome::NoAnswer, 0),
                (CallOutcome::Missed, 0),
                (CallOutcome::Answered, 600_000),
            ]
        );
        assert_eq!(calls[3].people, ["anna", "me"]);
        assert_eq!(
            s.messages("c1", None, 50, "me").unwrap().len(),
            4,
            "legs show nothing in the chat"
        );
    }

    #[test]
    fn a_call_is_live_while_somebody_is_in_it() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Direct, 10).unwrap();
        let leg = |joined_ms, left_ms| {
            Content::new(Body::CallLeft {
                joined_ms,
                left_ms,
                call: None,
            })
        };
        let live = |now| s.calls(10).unwrap()[0].is_live(now);
        s.apply(
            "c1",
            &Content::new(Body::Call { video: false }),
            1,
            "anna",
            1_000,
            false,
        )
        .unwrap();
        assert!(live(2_000), "just started, nobody told yet");
        assert!(!live(1_000 + 3 * 60_000), "nobody ever got in");
        // Anna gets in, then me.
        s.apply("c1", &leg(1_500, 0), 2, "anna", 1_500, false)
            .unwrap();
        s.apply("c1", &leg(9_000, 0), 3, "me", 9_000, true).unwrap();
        assert!(live(600_000));
        // I leave; Anna is still there.
        s.apply("c1", &leg(9_000, 300_000), 4, "me", 300_000, true)
            .unwrap();
        assert!(live(400_000));
        // Anna leaves: over, with its length. Her "got in" arriving late
        // again changes nothing.
        s.apply("c1", &leg(1_500, 400_000), 5, "anna", 400_000, false)
            .unwrap();
        s.apply("c1", &leg(1_500, 0), 6, "anna", 1_500, false)
            .unwrap();
        let c = &s.calls(10).unwrap()[0];
        assert!(!c.is_live(401_000));
        assert_eq!(c.outcome("me"), CallOutcome::Answered);
        assert_eq!(c.duration_ms(), 399_000);
    }

    #[test]
    fn a_call_left_open_by_a_crash_ends_after_hours() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Direct, 10).unwrap();
        s.apply(
            "c1",
            &Content::new(Body::Call { video: true }),
            1,
            "me",
            1_000,
            true,
        )
        .unwrap();
        let got_in = Content::new(Body::CallLeft {
            joined_ms: 1_000,
            left_ms: 0,
            call: None,
        });
        s.apply("c1", &got_in, 2, "me", 1_000, true).unwrap();
        let c = &s.calls(10).unwrap()[0];
        assert!(c.is_live(3 * 3600 * 1000));
        assert!(!c.is_live(5 * 3600 * 1000));
    }

    #[test]
    fn a_leg_may_come_before_its_call_or_name_it() {
        let s = Store::in_memory().unwrap();
        s.save_chat("g", ChatKind::Group, 10).unwrap();
        // My device told before the announcement reached it.
        let mine = Content::new(Body::CallLeft {
            joined_ms: 10_000,
            left_ms: 70_000,
            call: None,
        });
        s.apply("g", &mine, 1, "me", 70_000, true).unwrap();
        s.apply(
            "g",
            &Content::new(Body::Call { video: true }),
            2,
            "anna",
            9_000,
            false,
        )
        .unwrap();
        // A second call 30 seconds later: Luca's device names the first.
        let second = Content::new(Body::Call { video: false });
        s.apply("g", &second, 3, "luca", 39_000, false).unwrap();
        let first_id = s.calls(10).unwrap()[1].id.clone();
        let luca = Content::new(Body::CallLeft {
            joined_ms: 40_000,
            left_ms: 50_000,
            call: Some(first_id),
        });
        s.apply("g", &luca, 4, "luca", 50_000, false).unwrap();
        let calls = s.calls(10).unwrap();
        assert_eq!(
            calls[0].people,
            ["me"],
            "the time rule picks the latest call"
        );
        assert_eq!(calls[1].people, ["luca"], "named, it goes where it says");
    }

    #[test]
    fn chat_list_messages_reactions_polls() {
        let s = Store::in_memory().unwrap();
        s.save_user(&user("me", "Damian")).unwrap();
        s.save_user(&user("anna", "Anna")).unwrap();
        assert_eq!(s.user("anna").unwrap().unwrap().presence, Presence::Busy);

        s.save_chat("c1", ChatKind::Direct, 10).unwrap();
        s.set_members("c1", &["me".into(), "anna".into()]).unwrap();
        assert_eq!(s.direct_chat_with("me", "anna").unwrap(), Some("c1".into()));

        let hello = text("ciao");
        assert!(s.apply("c1", &hello, 5, "anna", 20, false).unwrap());
        assert!(
            !s.apply("c1", &hello, 5, "anna", 20, false).unwrap(),
            "duplicates ignored"
        );
        let poll = Content::new(Body::Poll {
            question: "Pizza?".into(),
            options: vec!["Sì".into(), "No".into()],
            multiple: false,
        });
        s.apply("c1", &poll, 6, "me", 21, true).unwrap();
        let vote = |user: &str, choices: Vec<u16>| {
            let v = Content::new(Body::Vote {
                poll: poll.id.clone(),
                choices,
            });
            s.apply("c1", &v, 7, user, 22, false).unwrap();
        };
        vote("anna", vec![0]);
        vote("me", vec![1]);
        vote("anna", vec![1]);
        let react = Content::new(Body::Reaction {
            target: hello.id.clone(),
            emoji: "👍".into(),
        });
        s.apply("c1", &react, 8, "me", 23, true).unwrap();
        let edit = Content::new(Body::Edit {
            target: hello.id.clone(),
            text: "ciao a tutti".into(),
        });
        s.apply("c1", &edit, 9, "anna", 24, false).unwrap();

        let chats = s.chats("me").unwrap();
        assert_eq!(chats[0].title, "Anna");
        assert_eq!(chats[0].unread, 1);
        assert_eq!(chats[0].last_preview, "📊 Pizza?");

        let msgs = s.messages("c1", None, 50, "me").unwrap();
        assert_eq!(msgs.len(), 2);
        assert!(msgs[0].edited);
        assert!(matches!(&msgs[0].content.body, Body::Text { text, .. } if text == "ciao a tutti"));
        assert_eq!(
            msgs[0].reactions,
            vec![("👍".to_string(), vec!["me".to_string()])]
        );
        assert_eq!(
            msgs[1].tally,
            Some(PollTally {
                counts: vec![0, 2],
                voters: 2,
                mine: vec![1],
                // Anna changed her mind last, so she comes last.
                who: vec!["me".into(), "anna".into()]
            })
        );

        // Same reaction again removes it.
        s.apply("c1", &react, 10, "me", 25, true).unwrap();
        assert!(
            s.messages("c1", None, 50, "me").unwrap()[0]
                .reactions
                .is_empty()
        );

        let read = Content::new(Body::Read {
            up_to: poll.id.clone(),
        });
        s.apply("c1", &read, 11, "anna", 26, false).unwrap();
        assert_eq!(s.read_by("c1", 6, "me").unwrap(), 1);
        assert_eq!(s.read_by("c1", 7, "me").unwrap(), 0);
    }

    #[test]
    fn a_deleted_message_leaves_nothing_behind() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Group, 10).unwrap();
        let secret = text("la password è 1234");
        s.apply("c1", &secret, 1, "anna", 20, false).unwrap();
        let react = Content::new(Body::Reaction {
            target: secret.id.clone(),
            emoji: "👍".into(),
        });
        s.apply("c1", &react, 2, "me", 21, true).unwrap();
        let delete = Content::new(Body::Delete {
            target: secret.id.clone(),
        });

        // Only its author can withdraw it.
        s.apply("c1", &delete, 3, "me", 22, true).unwrap();
        let msgs = s.messages("c1", None, 50, "me").unwrap();
        assert!(!msgs[0].deleted);
        assert_eq!(msgs[0].content.preview(), "la password è 1234");

        s.apply("c1", &delete, 4, "anna", 23, false).unwrap();
        let msgs = s.messages("c1", None, 50, "me").unwrap();
        assert_eq!(msgs.len(), 1, "its place stays");
        assert!(msgs[0].deleted);
        assert_eq!(msgs[0].content.id, secret.id);
        assert!(matches!(&msgs[0].content.body, Body::Text { text, .. } if text.is_empty()));
        assert!(msgs[0].reactions.is_empty());
        assert_eq!(
            s.chats("me").unwrap()[0].last_preview,
            "Messaggio eliminato"
        );
        let on_disk: String =
            s.db.query_row(
                "SELECT body FROM messages WHERE id = ?1",
                [&secret.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!on_disk.contains("1234"), "{on_disk}");

        // A trillo is not a message to withdraw.
        let trillo = Content::new(Body::Trillo);
        s.apply("c1", &trillo, 5, "anna", 24, false).unwrap();
        let delete = Content::new(Body::Delete {
            target: trillo.id.clone(),
        });
        s.apply("c1", &delete, 6, "anna", 25, false).unwrap();
        let msgs = s.messages("c1", None, 50, "me").unwrap();
        assert!(!msgs[1].deleted);
        assert!(matches!(msgs[1].content.body, Body::Trillo));
    }

    #[test]
    fn a_message_deleted_for_me_stays_gone_here_only() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Group, 10).unwrap();
        let first = text("ciao");
        let poll = Content::new(Body::Poll {
            question: "Pizza?".into(),
            options: vec!["sì".into(), "no".into()],
            multiple: false,
        });
        s.apply("c1", &first, 1, "anna", 20, false).unwrap();
        s.apply("c1", &poll, 2, "anna", 21, false).unwrap();
        let vote = Content::new(Body::Vote {
            poll: poll.id.clone(),
            choices: vec![0],
        });
        s.apply("c1", &vote, 3, "me", 22, true).unwrap();
        assert_eq!(s.chats("me").unwrap()[0].last_preview, "📊 Pizza?");

        s.hide_message("c1", &poll.id).unwrap();
        let msgs = s.messages("c1", None, 50, "me").unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].content.id, first.id);
        assert_eq!(s.chats("me").unwrap()[0].last_preview, "ciao");
        let votes: i64 =
            s.db.query_row("SELECT COUNT(*) FROM votes", [], |r| r.get(0))
                .unwrap();
        assert_eq!(votes, 0);

        // Heard again (a replay, a history): it does not come back.
        s.apply("c1", &poll, 2, "anna", 21, false).unwrap();
        assert_eq!(s.messages("c1", None, 50, "me").unwrap().len(), 1);
        // An edit for it finds nothing; new messages still arrive.
        s.apply("c1", &text("dopo"), 4, "anna", 23, false).unwrap();
        assert_eq!(s.messages("c1", None, 50, "me").unwrap().len(), 2);

        s.hide_message("c1", &first.id).unwrap();
        s.hide_message("c1", "dopo-non-esiste").unwrap();
        assert_eq!(s.chats("me").unwrap()[0].last_preview, "dopo");
    }

    #[test]
    fn files_of_a_chat_reach_past_the_screen_newest_first() {
        let s = Store::in_memory().unwrap();
        s.save_chat("c1", ChatKind::Group, 10).unwrap();
        s.save_chat("c2", ChatKind::Group, 10).unwrap();
        let file = |name: &str| {
            Content::new(Body::File {
                file: FileRef {
                    blob: format!("b-{name}"),
                    key: vec![0; 32],
                    name: name.into(),
                    size: 10,
                    mime: String::new(),
                    deflate: false,
                },
                caption: String::new(),
                forwarded_from: None,
            })
        };
        let old = file("vecchio.pdf");
        s.apply("c1", &old, 1, "anna", 10, false).unwrap();
        for i in 2..200 {
            s.apply("c1", &text("chiacchiere"), i, "anna", 10 + i as i64, false)
                .unwrap();
        }
        let gone = file("tolto.txt");
        s.apply("c1", &gone, 200, "me", 300, true).unwrap();
        s.apply("c1", &file("nuovo.png"), 201, "luca", 301, false)
            .unwrap();
        s.apply("c2", &file("altrove.pdf"), 1, "anna", 5, false)
            .unwrap();
        s.hide_message("c1", &gone.id).unwrap();

        let names: Vec<String> = s
            .files("c1")
            .unwrap()
            .into_iter()
            .map(|m| match m.content.body {
                Body::File { file, .. } => file.name,
                _ => String::new(),
            })
            .collect();
        assert_eq!(names, ["nuovo.png", "vecchio.pdf"]);
        // To show the old file the screen needs every message since it.
        assert_eq!(s.messages_from("c1", 1).unwrap(), 200);
    }

    #[test]
    fn trillo_floats_the_chat_until_read() {
        let s = Store::in_memory().unwrap();
        s.save_chat("a", ChatKind::Group, 1).unwrap();
        s.save_chat("b", ChatKind::Group, 1).unwrap();
        s.apply("a", &text("x"), 1, "anna", 100, false).unwrap();
        s.apply("b", &Content::new(Body::Trillo), 2, "anna", 50, false)
            .unwrap();
        let chats = s.chats("me").unwrap();
        assert_eq!(chats[0].id, "b");
        assert!(chats[0].trillo);
        s.mark_read("b").unwrap();
        assert_eq!(s.chats("me").unwrap()[0].id, "a");
    }

    #[test]
    fn last_trillo_per_person_and_chat() {
        let s = Store::in_memory().unwrap();
        s.save_chat("a", ChatKind::Group, 1).unwrap();
        s.save_chat("b", ChatKind::Group, 1).unwrap();
        s.apply("a", &Content::new(Body::Trillo), 1, "me", 100, true)
            .unwrap();
        s.apply("a", &Content::new(Body::Trillo), 2, "anna", 200, false)
            .unwrap();
        // Replayed or late: the newest time stays.
        s.apply("a", &Content::new(Body::Trillo), 3, "me", 50, true)
            .unwrap();
        assert_eq!(s.last_trillo_at("a", "me").unwrap(), Some(100));
        assert_eq!(s.last_trillo_at("a", "anna").unwrap(), Some(200));
        assert_eq!(s.last_trillo_at("b", "me").unwrap(), None);
        let chats = s.chats("me").unwrap();
        let a = chats.iter().find(|c| c.id == "a").unwrap();
        let b = chats.iter().find(|c| c.id == "b").unwrap();
        assert_eq!(a.my_trillo_at, Some(100));
        assert_eq!(b.my_trillo_at, None);
    }
}
