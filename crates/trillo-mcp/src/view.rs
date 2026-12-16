//! How messages, chats and events look to an agent: plain JSON with
//! readable names and times.

use std::collections::HashMap;

use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use trillo_core::calendar::CalendarEvent;
use trillo_core::content::{Body, FileRef, Rsvp};
use trillo_core::store::{ChatSummary, Message, User};
use trillo_protocol::{Presence, api::ChatKind};

/// Names of the people of the team, by id.
pub struct Names {
    pub me: String,
    names: HashMap<String, String>,
}

impl Names {
    pub fn new(me: &str, users: &[User]) -> Self {
        Self {
            me: me.to_string(),
            names: users
                .iter()
                .map(|u| (u.id.clone(), u.name.clone()))
                .collect(),
        }
    }

    pub fn of(&self, id: &str) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| "Sconosciuto".to_string())
    }
}

/// Milliseconds since 1970 as RFC 3339 in this computer's time zone.
pub fn time(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false))
        .unwrap_or_default()
}

/// An RFC 3339 time (or a date) as milliseconds since 1970.
pub fn parse_time(text: &str) -> Result<i64, String> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(text) {
        return Ok(t.timestamp_millis());
    }
    if let Ok(t) = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M"))
    {
        return Local
            .from_local_datetime(&t)
            .earliest()
            .map(|t| t.timestamp_millis())
            .ok_or_else(|| format!("orario inesistente: {text}"));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Local
            .from_local_datetime(&d.and_hms_opt(0, 0, 0).expect("midnight exists"))
            .earliest()
            .map(|t| t.timestamp_millis())
            .ok_or_else(|| format!("data inesistente: {text}"));
    }
    Err(format!(
        "time not understood: {text} (use RFC 3339, for example 2026-12-16T15:00:00+01:00)"
    ))
}

pub fn kind(k: ChatKind) -> &'static str {
    match k {
        ChatKind::Direct => "direct",
        ChatKind::Group => "group",
        ChatKind::Team => "team",
    }
}

pub fn presence(p: Presence) -> &'static str {
    match p {
        Presence::Automatic => "automatic",
        Presence::Available => "available",
        Presence::Busy => "busy",
        Presence::DoNotDisturb => "do_not_disturb",
        Presence::Away => "away",
        Presence::Invisible => "offline",
    }
}

pub fn rsvp(r: Rsvp) -> &'static str {
    match r {
        Rsvp::Yes => "yes",
        Rsvp::Maybe => "maybe",
        Rsvp::No => "no",
    }
}

pub fn chat(c: &ChatSummary, names: &Names, free_until: Option<i64>) -> Value {
    json!({
        "id": c.id,
        "title": c.title,
        "kind": kind(c.kind),
        "members": c.members.iter().map(|m| json!({"user_id": m, "name": names.of(m)})).collect::<Vec<_>>(),
        "last_message_at": (c.last_at > 0).then(|| time(c.last_at)),
        "last_message": c.last_preview,
        "unread": c.unread,
        "trillo_waiting": c.trillo,
        "pinned": c.pinned,
        "muted": c.muted,
        "archived": c.archived,
        "free_until": free_until.map(time),
    })
}

/// Whether the message is a bubble someone sees (reactions, votes, read
/// marks and the like only change other messages).
pub fn visible(m: &Message) -> bool {
    !m.deleted
        && matches!(
            m.content.body,
            Body::Text { .. }
                | Body::File { .. }
                | Body::Voice { .. }
                | Body::Sticker { .. }
                | Body::Poll { .. }
                | Body::Trillo
                | Body::Event(_)
                | Body::Call { .. }
                | Body::ChatMeta { .. }
                | Body::Unsupported
        )
}

/// What kind of file it is, for an agent: "image", "video", "audio",
/// "document" or "other".
pub fn file_kind(f: &FileRef) -> &'static str {
    let mime = f.mime.to_ascii_lowercase();
    let ext = f
        .name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if mime.starts_with("image/") || matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
    {
        "image"
    } else if mime.starts_with("video/") {
        "video"
    } else if mime.starts_with("audio/") {
        "audio"
    } else if mime.starts_with("text/")
        || mime == "application/pdf"
        || matches!(
            ext.as_str(),
            "pdf"
                | "txt"
                | "md"
                | "csv"
                | "tsv"
                | "json"
                | "log"
                | "xml"
                | "html"
                | "rs"
                | "py"
                | "js"
                | "ts"
                | "toml"
                | "yaml"
                | "yml"
                | "ini"
                | "sql"
        )
    {
        "document"
    } else {
        "other"
    }
}

fn file(f: &FileRef) -> Value {
    json!({
        "name": f.name,
        "size": f.size,
        "type": f.mime,
        "kind": file_kind(f),
    })
}

/// The plain text of a message, as a person would read it.
pub fn text(m: &Message) -> String {
    match &m.content.body {
        Body::Text { text, .. } => text.clone(),
        Body::File { caption, .. } => caption.clone(),
        Body::Sticker { label, .. } => label.clone(),
        _ => m.content.preview(),
    }
}

pub fn message(m: &Message, names: &Names) -> Value {
    let mut v = json!({
        "message_id": m.content.id,
        "sender": (!m.sender.is_empty()).then(|| names.of(&m.sender)),
        "sender_id": (!m.sender.is_empty()).then(|| m.sender.clone()),
        "mine": m.sender == names.me,
        "time": time(m.at),
        "text": text(m),
    });
    let o = v.as_object_mut().expect("an object");
    if m.sender.is_empty() {
        o.insert("system".into(), true.into());
    }
    if m.edited {
        o.insert("edited".into(), true.into());
    }
    match &m.content.body {
        Body::Text {
            reply_to,
            forwarded_from,
            link,
            ..
        } => {
            if let Some(r) = reply_to {
                o.insert("reply_to".into(), r.clone().into());
            }
            if let Some(f) = forwarded_from {
                o.insert("forwarded_from".into(), f.clone().into());
            }
            if let Some(l) = link {
                o.insert(
                    "link".into(),
                    json!({"url": l.url, "title": l.title, "description": l.description, "site": l.site}),
                );
            }
        }
        Body::File {
            file: f,
            forwarded_from,
            ..
        } => {
            o.insert("file".into(), file(f));
            if let Some(f) = forwarded_from {
                o.insert("forwarded_from".into(), f.clone().into());
            }
        }
        Body::Voice { duration_ms, .. } => {
            o.insert(
                "voice_message".into(),
                json!({"seconds": duration_ms.div_ceil(1000)}),
            );
        }
        Body::Sticker { .. } => {
            o.insert("sticker".into(), true.into());
        }
        Body::Poll {
            question,
            options,
            multiple,
        } => {
            let tally = m.tally.clone().unwrap_or_default();
            o.insert(
                "poll".into(),
                json!({
                    "question": question,
                    "multiple": multiple,
                    "options": options.iter().enumerate().map(|(i, text)| json!({
                        "index": i,
                        "text": text,
                        "votes": tally.counts.get(i).copied().unwrap_or(0),
                    })).collect::<Vec<_>>(),
                    "voters": tally.voters,
                    "voted_by": tally.who.iter().map(|w| names.of(w)).collect::<Vec<_>>(),
                    "my_choices": tally.mine,
                }),
            );
        }
        Body::Event(_) => {
            if let Some(e) = &m.event {
                o.insert("event".into(), event(e, names));
            }
        }
        Body::Call { video } => {
            o.insert("call".into(), json!({"video": video}));
        }
        Body::Trillo => {
            o.insert("trillo".into(), true.into());
        }
        _ => {}
    }
    if !m.reactions.is_empty() {
        o.insert(
            "reactions".into(),
            m.reactions
                .iter()
                .map(|(emoji, who)| {
                    json!({
                        "emoji": emoji,
                        "count": who.len(),
                        "mine": who.contains(&names.me),
                        "people": who.iter().map(|w| names.of(w)).collect::<Vec<_>>(),
                    })
                })
                .collect::<Vec<_>>()
                .into(),
        );
    }
    v
}

pub fn event(e: &CalendarEvent, names: &Names) -> Value {
    json!({
        "event_id": e.id,
        "chat_id": e.chat_id,
        "title": e.info.title,
        "start": time(e.info.start_ms),
        "end": time(e.info.end_ms),
        "notes": e.info.notes,
        "online": e.info.online,
        "reminder_minutes": e.info.reminder_min,
        "organizer": names.of(&e.creator),
        "cancelled": e.cancelled,
        "invited": e.invited.iter().map(|u| json!({
            "user_id": u,
            "name": names.of(u),
            "answer": e.answer_of(u).map(rsvp),
        })).collect::<Vec<_>>(),
        "my_answer": e.answer_of(&names.me).map(rsvp),
    })
}

/// Whether every word of the query begins a word of the text (case and
/// accents as typed do not matter for plain letters).
pub fn matches(text: &str, words: &[String]) -> bool {
    let lower = text.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    words
        .iter()
        .all(|w| tokens.iter().any(|t| t.starts_with(w.as_str())) || lower.contains(w.as_str()))
}

/// A short piece of `text` around the first word found.
pub fn snippet(text: &str, words: &[String]) -> String {
    let lower = text.to_lowercase();
    let at = words
        .iter()
        .filter_map(|w| lower.find(w.as_str()))
        .min()
        .unwrap_or(0);
    let chars: Vec<char> = text.chars().collect();
    let start_char = lower[..at.min(lower.len())]
        .chars()
        .count()
        .saturating_sub(60);
    let end_char = (start_char + 200).min(chars.len());
    let mut s: String = chars[start_char..end_char].iter().collect();
    if start_char > 0 {
        s.insert(0, '…');
    }
    if end_char < chars.len() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_match_as_prefixes() {
        let w = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(matches(
            "Riunione di giovedì con Rossi",
            &w(&["riun", "ross"])
        ));
        assert!(!matches("Riunione di giovedì", &w(&["riun", "venerd"])));
        assert!(matches("Ciao, città!", &w(&["citt"])));
    }

    #[test]
    fn snippets_stay_short_around_the_word() {
        let long = format!("{} parola chiave {}", "a".repeat(300), "b".repeat(300));
        let s = snippet(&long, &["chiave".to_string()]);
        assert!(s.contains("chiave") && s.starts_with('…') && s.ends_with('…'));
        assert!(s.chars().count() <= 202);
    }

    #[test]
    fn times_round_trip() {
        let ms = 1_765_000_000_000;
        assert_eq!(parse_time(&time(ms)).unwrap(), ms);
        assert!(parse_time("2026-12-16").is_ok());
        assert!(parse_time("2026-12-16T15:30").is_ok());
        assert!(parse_time("domani").is_err());
    }
}
