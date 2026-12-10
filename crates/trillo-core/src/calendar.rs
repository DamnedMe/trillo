//! The calendar. Events travel as encrypted chat messages ([`Body::Event`]
//! and friends), so the server never sees a title or a time; the members of
//! the chat are the people invited. This module keeps them in the local
//! archive and answers the calendar's questions: what is on this week, what
//! comes next, who would be double-booked.
//!
//! [`Body::Event`]: crate::content::Body::Event

use rusqlite::{OptionalExtension, params};
use trillo_protocol::api::{ChatId, UserId};

use crate::content::{EventInfo, MessageId, Rsvp};
use crate::store::{Store, StoreResult};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
  chat_id TEXT NOT NULL, id TEXT NOT NULL, creator TEXT NOT NULL,
  start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, info TEXT NOT NULL,
  cancelled INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (chat_id, id)
);
CREATE INDEX IF NOT EXISTS events_by_time ON events (start_ms);
CREATE TABLE IF NOT EXISTS rsvps (
  chat_id TEXT NOT NULL, event TEXT NOT NULL, user_id TEXT NOT NULL, answer TEXT NOT NULL,
  PRIMARY KEY (chat_id, event, user_id)
);
";

/// Longest event accepted (a week): protects the calendar from nonsense.
const MAX_LENGTH_MS: i64 = 7 * 24 * 3600 * 1000;

/// An event as the calendar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub chat_id: ChatId,
    pub id: MessageId,
    pub creator: UserId,
    pub info: EventInfo,
    pub cancelled: bool,
    /// The chat's members: the people invited.
    pub invited: Vec<UserId>,
    /// Answers so far.
    pub answers: Vec<(UserId, Rsvp)>,
}

impl CalendarEvent {
    pub fn answer_of(&self, user: &str) -> Option<Rsvp> {
        self.answers
            .iter()
            .find(|(u, _)| u == user)
            .map(|(_, a)| *a)
    }

    /// How many said yes, maybe, no.
    pub fn counts(&self) -> (u32, u32, u32) {
        let count = |want: Rsvp| self.answers.iter().filter(|(_, a)| *a == want).count() as u32;
        (count(Rsvp::Yes), count(Rsvp::Maybe), count(Rsvp::No))
    }

    /// Whether `user` is expected there (invited, not declined, not off).
    pub fn occupies(&self, user: &str) -> bool {
        !self.cancelled
            && self.invited.iter().any(|u| u == user)
            && self.answer_of(user) != Some(Rsvp::No)
    }

    pub fn overlaps(&self, start_ms: i64, end_ms: i64) -> bool {
        self.info.start_ms < end_ms && start_ms < self.info.end_ms
    }
}

/// Whether an event's times make sense.
pub fn valid(info: &EventInfo) -> bool {
    !info.title.trim().is_empty()
        && info.end_ms > info.start_ms
        && info.end_ms - info.start_ms <= MAX_LENGTH_MS
}

/// Who among `people` already has something else between `start` and `end`,
/// with the title of the first clash. `skip` is the event being moved.
pub fn conflicts(
    events: &[CalendarEvent],
    people: &[UserId],
    start_ms: i64,
    end_ms: i64,
    skip: Option<&str>,
) -> Vec<(UserId, String)> {
    let mut out = vec![];
    for person in people {
        if let Some(e) = events.iter().find(|e| {
            Some(e.id.as_str()) != skip && e.overlaps(start_ms, end_ms) && e.occupies(person)
        }) {
            out.push((person.clone(), e.info.title.clone()));
        }
    }
    out
}

fn answer_name(a: Rsvp) -> &'static str {
    match a {
        Rsvp::Yes => "yes",
        Rsvp::Maybe => "maybe",
        Rsvp::No => "no",
    }
}

fn answer_from(s: &str) -> Rsvp {
    match s {
        "yes" => Rsvp::Yes,
        "no" => Rsvp::No,
        _ => Rsvp::Maybe,
    }
}

impl Store {
    pub(crate) fn save_event(
        &self,
        chat: &str,
        id: &str,
        creator: &str,
        info: &EventInfo,
    ) -> StoreResult<()> {
        if !valid(info) {
            return Ok(());
        }
        self.db().execute(
            "INSERT OR IGNORE INTO events (chat_id, id, creator, start_ms, end_ms, info) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                chat,
                id,
                creator,
                info.start_ms,
                info.end_ms,
                serde_json::to_string(info).unwrap_or_default()
            ],
        )?;
        Ok(())
    }

    /// New details from the creator. Returns whether anything changed.
    pub(crate) fn update_event(
        &self,
        chat: &str,
        id: &str,
        sender: &str,
        info: &EventInfo,
    ) -> StoreResult<bool> {
        if !valid(info) {
            return Ok(false);
        }
        let changed = self.db().execute(
            "UPDATE events SET start_ms = ?4, end_ms = ?5, info = ?6 \
             WHERE chat_id = ?1 AND id = ?2 AND creator = ?3",
            params![
                chat,
                id,
                sender,
                info.start_ms,
                info.end_ms,
                serde_json::to_string(info).unwrap_or_default()
            ],
        )?;
        Ok(changed > 0)
    }

    pub(crate) fn cancel_event(&self, chat: &str, id: &str, sender: &str) -> StoreResult<bool> {
        Ok(self.db().execute(
            "UPDATE events SET cancelled = 1 WHERE chat_id = ?1 AND id = ?2 AND creator = ?3",
            [chat, id, sender],
        )? > 0)
    }

    pub(crate) fn save_rsvp(
        &self,
        chat: &str,
        event: &str,
        user: &str,
        answer: Rsvp,
    ) -> StoreResult<()> {
        self.db().execute(
            "INSERT INTO rsvps (chat_id, event, user_id, answer) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(chat_id, event, user_id) DO UPDATE SET answer = ?4",
            [chat, event, user, answer_name(answer)],
        )?;
        Ok(())
    }

    pub fn event(&self, chat: &str, id: &str) -> StoreResult<Option<CalendarEvent>> {
        let row = self
            .db()
            .query_row(
                "SELECT chat_id, id, creator, info, cancelled FROM events \
                 WHERE chat_id = ?1 AND id = ?2",
                [chat, id],
                event_row,
            )
            .optional()?;
        row.map(|e| self.complete(e)).transpose()
    }

    /// Events overlapping `from..to` in the chats I am still in, earliest
    /// first, cancelled ones included (the calendar shows them struck out).
    pub fn events_between(&self, from_ms: i64, to_ms: i64) -> StoreResult<Vec<CalendarEvent>> {
        let mut stmt = self.db().prepare(
            "SELECT e.chat_id, e.id, e.creator, e.info, e.cancelled FROM events e \
             JOIN chats c ON c.id = e.chat_id AND c.active = 1 \
             WHERE e.start_ms < ?2 AND e.end_ms > ?1 ORDER BY e.start_ms, e.id",
        )?;
        let rows: Vec<CalendarEvent> = stmt
            .query_map(params![from_ms, to_ms], event_row)?
            .collect::<StoreResult<_>>()?;
        rows.into_iter().map(|e| self.complete(e)).collect()
    }

    /// The next event for me that has not ended: not cancelled, not
    /// declined.
    pub fn next_event(&self, now_ms: i64, me: &str) -> StoreResult<Option<CalendarEvent>> {
        let soon = self.events_between(now_ms, now_ms + 60 * 24 * 3600 * 1000)?;
        Ok(soon.into_iter().find(|e| e.occupies(me)))
    }

    fn complete(&self, mut e: CalendarEvent) -> StoreResult<CalendarEvent> {
        e.invited = self.members(&e.chat_id)?;
        let mut stmt = self
            .db()
            .prepare("SELECT user_id, answer FROM rsvps WHERE chat_id = ?1 AND event = ?2")?;
        e.answers = stmt
            .query_map([&e.chat_id, &e.id], |r| {
                Ok((r.get::<_, String>(0)?, answer_from(&r.get::<_, String>(1)?)))
            })?
            .collect::<StoreResult<_>>()?;
        // Whoever plans a meeting is going, unless they say otherwise.
        if e.answer_of(&e.creator).is_none() {
            e.answers.push((e.creator.clone(), Rsvp::Yes));
        }
        Ok(e)
    }
}

fn event_row(r: &rusqlite::Row) -> rusqlite::Result<CalendarEvent> {
    let info: String = r.get(3)?;
    Ok(CalendarEvent {
        chat_id: r.get(0)?,
        id: r.get(1)?,
        creator: r.get(2)?,
        info: serde_json::from_str(&info).unwrap_or(EventInfo {
            title: String::new(),
            start_ms: 0,
            end_ms: 0,
            notes: String::new(),
            online: false,
            reminder_min: 0,
        }),
        cancelled: r.get::<_, i64>(4)? != 0,
        invited: vec![],
        answers: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Body, Content};
    use trillo_protocol::api::ChatKind;

    const H: i64 = 3600 * 1000;

    fn info(title: &str, start: i64, hours: i64) -> EventInfo {
        EventInfo {
            title: title.into(),
            start_ms: start,
            end_ms: start + hours * H,
            notes: String::new(),
            online: true,
            reminder_min: 10,
        }
    }

    #[test]
    fn events_answers_moves_and_clashes() {
        let s = Store::in_memory().unwrap();
        s.save_chat("g", ChatKind::Group, 0).unwrap();
        s.set_members("g", &["anna".into(), "bruno".into(), "me".into()])
            .unwrap();
        let ev = Content::new(Body::Event(info("Demo", 10 * H, 1)));
        s.apply("g", &ev, 1, "anna", 1, false).unwrap();
        let rsvp = |who: &str, a: Rsvp, seq: u64| {
            let c = Content::new(Body::Rsvp {
                event: ev.id.clone(),
                answer: a,
            });
            s.apply("g", &c, seq, who, 2, false).unwrap();
        };
        rsvp("bruno", Rsvp::No, 2);
        rsvp("me", Rsvp::Maybe, 3);
        rsvp("me", Rsvp::Yes, 4);

        let week = s.events_between(0, 24 * H).unwrap();
        assert_eq!(week.len(), 1);
        let e = &week[0];
        assert_eq!(e.invited.len(), 3);
        assert_eq!(e.counts(), (2, 0, 1)); // Anna planned it: she is going
        assert_eq!(e.answer_of("me"), Some(Rsvp::Yes));
        assert!(e.occupies("me") && !e.occupies("bruno"));
        assert_eq!(s.next_event(9 * H, "me").unwrap().unwrap().id, ev.id);

        // Somebody else cannot move it; the creator can.
        let mv = |who: &str, seq: u64| {
            let c = Content::new(Body::EventUpdate {
                event: ev.id.clone(),
                info: info("Demo", 14 * H, 1),
            });
            s.apply("g", &c, seq, who, 3, false).unwrap();
        };
        mv("bruno", 5);
        assert_eq!(s.event("g", &ev.id).unwrap().unwrap().info.start_ms, 10 * H);
        mv("anna", 6);
        assert_eq!(s.event("g", &ev.id).unwrap().unwrap().info.start_ms, 14 * H);
        // The bubble in the chat shows the new time too.
        let msgs = s.messages("g", None, 10, "me").unwrap();
        let bubble = msgs.iter().find(|m| m.content.id == ev.id).unwrap();
        assert!(matches!(&bubble.content.body, Body::Event(i) if i.start_ms == 14 * H));
        assert!(bubble.event.is_some());

        let people = vec!["anna".to_string(), "bruno".to_string(), "me".to_string()];
        let clash = conflicts(&week_after(&s), &people, 14 * H + H / 2, 16 * H, None);
        assert_eq!(clash.len(), 2, "{clash:?}"); // Bruno said no
        assert!(conflicts(&week_after(&s), &people, 14 * H, 15 * H, Some(&ev.id)).is_empty());

        let cancel = Content::new(Body::EventCancel {
            event: ev.id.clone(),
        });
        s.apply("g", &cancel, 7, "anna", 4, false).unwrap();
        assert!(s.event("g", &ev.id).unwrap().unwrap().cancelled);
        assert!(s.next_event(9 * H, "me").unwrap().is_none());

        // Nonsense times are ignored.
        let bad = Content::new(Body::Event(info("Rotto", 5 * H, -1)));
        s.apply("g", &bad, 8, "anna", 5, false).unwrap();
        assert!(s.event("g", &bad.id).unwrap().is_none());
    }

    fn week_after(s: &Store) -> Vec<CalendarEvent> {
        s.events_between(0, 48 * H).unwrap()
    }
}
