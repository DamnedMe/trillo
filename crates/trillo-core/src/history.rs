//! The chat history a device hands to another device of the same account.
//!
//! A device that has just been linked finds on the server only what was
//! said after it came in: what was said before was encrypted for the
//! devices of then. So the computer that let it in copies its own archive
//! (conversations, messages, reactions, votes, read marks, calendar), seals
//! it with a key that only the two of them have, and leaves it on the
//! server for the new device to take once.
//!
//! The copy says up to which event it goes ([`History::through`]): the new
//! device takes the copy first and then, of the events it receives, applies
//! only the later ones. A reaction is a switch, and applying one twice
//! would turn it off again.

use rusqlite::{params_from_iter, types::Value as Sql};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::{Store, StoreResult};

const VERSION: u32 = 1;

/// The tables that travel, with their columns: the names come from here,
/// never from a history that was received. `keep` says whether a row that
/// is already there stays as it is.
const TABLES: &[(&str, &[&str], bool)] = &[
    (
        "users",
        &["id", "name", "presence", "status", "avatar", "devices"],
        true,
    ),
    (
        "chats",
        &[
            "id",
            "kind",
            "title",
            "created_at",
            "last_at",
            "last_preview",
            "unread",
            "trillo",
            "pinned",
            "muted",
            "active",
        ],
        false,
    ),
    ("chat_members", &["chat_id", "user_id"], false),
    (
        "chat_flags",
        &[
            "chat_id",
            "archived",
            "hidden",
            "cleared_seq",
            "owner",
            "gone",
        ],
        false,
    ),
    (
        "messages",
        &[
            "chat_id", "id", "seq", "sender", "at", "body", "edited", "deleted",
        ],
        false,
    ),
    (
        "reactions",
        &["chat_id", "target", "user_id", "emoji"],
        false,
    ),
    ("votes", &["chat_id", "poll", "user_id", "choices"], false),
    ("reads", &["chat_id", "user_id", "up_to_seq"], false),
    (
        "events",
        &[
            "chat_id",
            "id",
            "creator",
            "start_ms",
            "end_ms",
            "info",
            "cancelled",
        ],
        false,
    ),
    ("rsvps", &["chat_id", "event", "user_id", "answer"], false),
    (
        "call_legs",
        &["chat_id", "call_id", "user_id", "joined", "left_at"],
        false,
    ),
];

/// A copy of an archive, as it travels (JSON, then sealed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct History {
    pub version: u32,
    /// The archive this was copied from had applied every event up to
    /// this one.
    pub through: u64,
    tables: Vec<Table>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Table {
    name: String,
    rows: Vec<Vec<Value>>,
}

/// How much a history holds, to tell the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HistorySize {
    pub chats: u32,
    pub messages: u32,
}

impl History {
    pub fn size(&self) -> HistorySize {
        let rows = |name: &str| {
            self.tables
                .iter()
                .find(|t| t.name == name)
                .map_or(0, |t| t.rows.len() as u32)
        };
        HistorySize {
            chats: rows("chats"),
            messages: rows("messages"),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Reads a history; one made by a newer Trillo is refused.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let history: Self = serde_json::from_slice(bytes).ok()?;
        (history.version == VERSION).then_some(history)
    }
}

impl Store {
    /// Copies this archive. With `latest`, only that many messages of each
    /// conversation, the most recent ones.
    pub fn export_history(&self, latest: Option<u32>) -> StoreResult<History> {
        let tx = self.db().unchecked_transaction()?;
        let mut tables = vec![];
        for (name, columns, _) in TABLES {
            let list = columns.join(", ");
            let sql = match (*name, latest) {
                ("messages", Some(_)) => format!(
                    "SELECT {list} FROM (SELECT *, ROW_NUMBER() OVER \
                     (PARTITION BY chat_id ORDER BY seq DESC) AS place FROM messages) \
                     WHERE place <= ?1 ORDER BY chat_id, seq"
                ),
                _ => format!("SELECT {list} FROM {name}"),
            };
            let mut query = tx.prepare(&sql)?;
            let limit: Vec<i64> = match (*name, latest) {
                ("messages", Some(n)) => vec![i64::from(n)],
                _ => vec![],
            };
            let rows = query
                .query_map(params_from_iter(limit), |row| {
                    (0..columns.len())
                        .map(|i| {
                            Ok(match row.get::<_, Sql>(i)? {
                                Sql::Integer(n) => Value::from(n),
                                Sql::Real(x) => Value::from(x),
                                Sql::Text(t) => Value::from(t),
                                Sql::Null | Sql::Blob(_) => Value::Null,
                            })
                        })
                        .collect::<rusqlite::Result<Vec<Value>>>()
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            tables.push(Table {
                name: name.to_string(),
                rows,
            });
        }
        let through = self.cursor()?;
        tx.commit()?;
        Ok(History {
            version: VERSION,
            through,
            tables,
        })
    }

    /// Puts a history into this archive, all of it or nothing, and
    /// remembers how far it goes: see [`Store::history_through`].
    pub fn import_history(&self, history: &History) -> StoreResult<()> {
        self.merge_history(history, false)
    }

    /// Adds what a history has and this archive lacks, changing nothing
    /// that is here already (the backup of the chats, brought back on a
    /// device in use).
    pub fn restore_history(&self, history: &History) -> StoreResult<()> {
        self.merge_history(history, true)
    }

    fn merge_history(&self, history: &History, only_missing: bool) -> StoreResult<()> {
        let tx = self.db().unchecked_transaction()?;
        for table in &history.tables {
            // A table this Trillo does not know is left out.
            let Some((name, columns, keep)) = TABLES.iter().find(|(n, ..)| *n == table.name) else {
                continue;
            };
            let marks = vec!["?"; columns.len()].join(", ");
            let verb = if *keep || only_missing {
                "IGNORE"
            } else {
                "REPLACE"
            };
            let mut insert = tx.prepare(&format!(
                "INSERT OR {verb} INTO {name} ({}) VALUES ({marks})",
                columns.join(", ")
            ))?;
            for row in table.rows.iter().filter(|r| r.len() == columns.len()) {
                insert.execute(params_from_iter(row.iter().map(|cell| match cell {
                    Value::Null => Sql::Null,
                    Value::Bool(b) => Sql::Integer(i64::from(*b)),
                    Value::Number(n) => match n.as_i64() {
                        Some(i) => Sql::Integer(i),
                        None => Sql::Real(n.as_f64().unwrap_or_default()),
                    },
                    Value::String(t) => Sql::Text(t.clone()),
                    other => Sql::Text(other.to_string()),
                })))?;
            }
        }
        if !only_missing {
            tx.execute(
                "INSERT OR REPLACE INTO notes (key, value) VALUES ('history_through', ?1)",
                [history.through as i64],
            )?;
        }
        tx.commit()
    }

    /// Up to which event this archive already holds what a history brought:
    /// the same events, received again, must not be applied twice.
    pub fn history_through(&self) -> StoreResult<u64> {
        Ok(self
            .note_number("history_through")?
            .map_or(0, |n| n.max(0) as u64))
    }
}

#[cfg(test)]
mod tests {
    use trillo_protocol::api::ChatKind;

    use super::*;
    use crate::content::{Body, Content};
    use crate::store::Account;

    fn text(id: &str, text: &str) -> Content {
        Content {
            id: id.into(),
            body: Body::Text {
                text: text.into(),
                reply_to: None,
                forwarded_from: None,
                link: None,
            },
        }
    }

    fn filled() -> Store {
        let store = Store::in_memory().unwrap();
        store
            .save_account(&Account {
                server: "http://localhost".into(),
                user_id: "anna".into(),
                device_id: "d1".into(),
                token: "t".into(),
            })
            .unwrap();
        store.save_chat("c1", ChatKind::Group, 10).unwrap();
        store.set_title("c1", "Prodotto").unwrap();
        store
            .set_members("c1", &["anna".into(), "bruno".into()])
            .unwrap();
        for (seq, id) in [(1u64, "m1"), (2, "m2"), (3, "m3")] {
            store
                .apply(
                    "c1",
                    &text(id, &format!("messaggio {seq}")),
                    seq,
                    "bruno",
                    100,
                    false,
                )
                .unwrap();
        }
        let like = Content {
            id: "r1".into(),
            body: Body::Reaction {
                target: "m2".into(),
                emoji: "👍".into(),
            },
        };
        store.apply("c1", &like, 4, "anna", 101, true).unwrap();
        store.set_cursor(4).unwrap();
        store
    }

    #[test]
    fn a_backup_adds_what_is_missing_and_changes_nothing_else() {
        let backup = filled().export_history(None).unwrap();
        // The device in use: the chat renamed since, one message only.
        let here = filled();
        here.set_title("c1", "Prodotto 2027").unwrap();
        here.set_cursor(90).unwrap();
        here.db()
            .execute("DELETE FROM messages WHERE id IN ('m1', 'm2')", [])
            .unwrap();
        here.restore_history(&backup).unwrap();
        let chat = here.chat("anna", "c1").unwrap().unwrap();
        assert_eq!(chat.title, "Prodotto 2027", "what is here stays");
        assert_eq!(here.messages("c1", None, 10, "anna").unwrap().len(), 3);
        assert_eq!(here.history_through().unwrap(), 0, "events are not skipped");
        assert_eq!(here.cursor().unwrap(), 90);
    }

    #[test]
    fn a_history_brings_everything_across() {
        let from = filled();
        let history = History::from_bytes(&from.export_history(None).unwrap().to_bytes()).unwrap();
        assert_eq!(history.through, 4);
        assert_eq!(
            history.size(),
            HistorySize {
                chats: 1,
                messages: 3
            }
        );

        let to = Store::in_memory().unwrap();
        to.import_history(&history).unwrap();
        assert_eq!(to.history_through().unwrap(), 4);
        let chat = to.chat("anna", "c1").unwrap().unwrap();
        assert_eq!(chat.title, "Prodotto");
        assert_eq!(
            chat.members,
            from.chat("anna", "c1").unwrap().unwrap().members
        );
        assert_eq!(
            to.messages("c1", None, 10, "anna").unwrap(),
            from.messages("c1", None, 10, "anna").unwrap()
        );
        // The new device's own place in the server's log is not touched.
        assert_eq!(to.cursor().unwrap(), 0);
    }

    #[test]
    fn a_short_history_keeps_the_latest_messages() {
        let history = filled().export_history(Some(2)).unwrap();
        assert_eq!(history.size().messages, 2);
        let to = Store::in_memory().unwrap();
        to.import_history(&history).unwrap();
        let kept: Vec<u64> = to
            .messages("c1", None, 10, "anna")
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect();
        assert_eq!(kept, [2, 3]);
    }

    #[test]
    fn what_is_not_a_history_is_refused() {
        assert!(History::from_bytes(b"{}").is_none());
        assert!(History::from_bytes(br#"{"version":99,"through":1,"tables":[]}"#).is_none());
        // Unknown tables and rows of the wrong width are left out.
        let odd = br#"{"version":1,"through":7,"tables":[
            {"name":"sqlite_master","rows":[["x"]]},
            {"name":"chat_members","rows":[["c1"],["c1","anna"]]}]}"#;
        let to = Store::in_memory().unwrap();
        to.import_history(&History::from_bytes(odd).unwrap())
            .unwrap();
        assert_eq!(to.members("c1").unwrap(), ["anna"]);
    }
}
