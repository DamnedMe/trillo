//! What travels inside an MLS application message.
//!
//! The server only sees ciphertext; once decrypted, every message is one
//! [`Content`] serialised as JSON. New kinds can be added later: an older
//! client shows them as "messaggio non supportato" instead of failing.

use serde::{Deserialize, Serialize};
use trillo_protocol::api::{BlobId, Notify};

/// A message identifier chosen by the sender, unique in the conversation.
/// Replies, reactions, votes and edits point at it.
pub type MessageId = String;

/// One decrypted message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    pub id: MessageId,
    #[serde(flatten)]
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Body {
    /// Text, possibly a reply or a forward.
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<MessageId>,
        /// Display name of the original author, when forwarded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        forwarded_from: Option<String>,
        /// A preview of the first link in the text, made by the sender's
        /// device and sent encrypted with the message, so that neither the
        /// server nor who reads ever opens the site (see ADR 017).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkPreview>,
    },
    /// A file stored encrypted on the server.
    File {
        file: FileRef,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        caption: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        forwarded_from: Option<String>,
    },
    /// A voice message (16 kHz ADPCM, see `trillo_media::voice`).
    Voice {
        file: FileRef,
        duration_ms: u32,
        /// Loudness bars (0 to 255) drawn before the file is downloaded.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        waveform: Vec<u8>,
    },
    /// A sticker: a small picture with a transparent background, shown
    /// without a bubble. The file is a PNG; the same file may be sent again
    /// in any chat without uploading it twice.
    Sticker {
        file: FileRef,
        /// What it shows, in the words of who made it (read aloud by
        /// screen readers).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        label: String,
    },
    /// A poll.
    Poll {
        question: String,
        options: Vec<String>,
        /// More than one option may be picked.
        multiple: bool,
    },
    /// A vote on a poll: the full current choice of this person (an empty
    /// list withdraws the vote).
    Vote { poll: MessageId, choices: Vec<u16> },
    /// An emoji reaction; sending the same one again removes it.
    Reaction { target: MessageId, emoji: String },
    /// The nudge.
    Trillo,
    /// A meeting or event for the members of this chat.
    Event(EventInfo),
    /// New details for an event I created (the whole new version).
    EventUpdate {
        event: MessageId,
        #[serde(flatten)]
        info: EventInfo,
    },
    /// Calls off an event I created.
    EventCancel { event: MessageId },
    /// My answer to an event.
    Rsvp { event: MessageId, answer: Rsvp },
    /// I started (or joined an empty) call in this chat; the room is the
    /// chat id. Shown as "Anna ha avviato una chiamata · Partecipa".
    Call { video: bool },
    /// I was in this chat's call from `joined_ms` to `left_ms` (my clock,
    /// milliseconds since 1970). Sent when I leave, by the device that was
    /// in the call, for the call history: its length, who was there, who
    /// missed it. `call` is the message that announced the call, when the
    /// device knows it; otherwise the call is the latest one announced
    /// before I joined (a minute of slack for clocks). Shows nothing in
    /// the chat.
    ///
    /// Also sent with `left_ms` 0 as soon as I get in: the call is going on
    /// while somebody is in it, so the chat offers to join only until the
    /// last one leaves. (Versions before this ignore it: 0 is before
    /// `joined_ms`.)
    CallLeft {
        joined_ms: i64,
        left_ms: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        call: Option<MessageId>,
    },
    /// New text for one of my own messages.
    Edit { target: MessageId, text: String },
    /// Withdraws one of my own messages.
    Delete { target: MessageId },
    /// Name or photo of a group.
    ChatMeta {
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avatar: Option<FileRef>,
    },
    /// Read up to this message (read receipts).
    Read { up_to: MessageId },
    /// A file of this chat is no longer on the server and this device
    /// has no copy: whoever has one, upload it again for me (the event
    /// tells which device asks). First only the devices of who sent the
    /// file answer; asked again (`anyone`), every computer that has it.
    /// Shows nothing in the chat.
    FileWanted {
        blob: BlobId,
        #[serde(default)]
        anyone: bool,
    },
    /// Answer to [`Body::FileWanted`]: the same file (same key) is on the
    /// server again as `again`, for a while. Shows nothing in the chat.
    FileAgain { blob: BlobId, again: BlobId },
    /// A kind this version does not know.
    #[serde(other)]
    Unsupported,
}

/// What an event is about and when (times in milliseconds since 1970, UTC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventInfo {
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Held as a call in this chat: "Entra" joins it.
    #[serde(default)]
    pub online: bool,
    /// Minutes before the start for the reminder (0: none).
    #[serde(default)]
    pub reminder_min: u32,
}

/// What a link leads to, as its page describes itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPreview {
    /// The address as it is opened (with its scheme).
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The site's own name, or its domain.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub site: String,
    /// The page's picture, re-encoded small and stored encrypted like a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<FileRef>,
}

/// An answer to an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rsvp {
    Yes,
    Maybe,
    No,
}

/// Where to download a file and how to open it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    pub blob: BlobId,
    #[serde(with = "trillo_protocol::api::b64")]
    pub key: Vec<u8>,
    pub name: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mime: String,
    /// The bytes were squeezed (deflate) before they were encrypted: text,
    /// tables and the like shrink a lot, photos and videos not at all, so
    /// only what shrinks is squeezed. Versions before this do not know it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deflate: bool,
}

impl FileRef {
    /// Every file a message points at (the file itself, a group photo, the
    /// picture of a link preview).
    pub fn all_in(body: &Body) -> Vec<&FileRef> {
        match body {
            Body::File { file, .. } | Body::Voice { file, .. } | Body::Sticker { file, .. } => {
                vec![file]
            }
            Body::ChatMeta {
                avatar: Some(file), ..
            } => vec![file],
            Body::Text {
                link:
                    Some(LinkPreview {
                        image: Some(file), ..
                    }),
                ..
            } => vec![file],
            _ => vec![],
        }
    }
}

impl Content {
    pub fn new(body: Body) -> Self {
        Self {
            id: new_message_id(),
            body,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("content always serialises")
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }

    /// One line for the chat list and notifications.
    pub fn preview(&self) -> String {
        match &self.body {
            Body::Text { text, .. } => text.lines().next().unwrap_or_default().to_string(),
            Body::File { file, .. } => format!("📎 {}", file.name),
            Body::Voice { duration_ms, .. } => {
                let s = duration_ms / 1000;
                format!("🎤 Messaggio vocale ({}:{:02})", s / 60, s % 60)
            }
            Body::Sticker { .. } => "🖼️ Adesivo".into(),
            Body::Poll { question, .. } => format!("📊 {question}"),
            Body::Trillo => "Trillo!".into(),
            Body::Event(info) => format!("📅 {}", info.title),
            Body::EventUpdate { info, .. } => format!("📅 Spostato: {}", info.title),
            Body::EventCancel { .. } => "📅 Evento annullato".into(),
            Body::Rsvp { .. } => String::new(),
            Body::Call { video: true } => "📹 Videochiamata avviata".into(),
            Body::Call { video: false } => "📞 Chiamata avviata".into(),
            Body::ChatMeta { title, .. } => format!("Nome del gruppo: {title}"),
            Body::Unsupported => "Messaggio non supportato da questa versione".into(),
            Body::Vote { .. }
            | Body::Reaction { .. }
            | Body::Edit { .. }
            | Body::Delete { .. }
            | Body::CallLeft { .. }
            | Body::FileWanted { .. }
            | Body::FileAgain { .. }
            | Body::Read { .. } => String::new(),
        }
    }

    /// What the phones that have Trillo closed are told about this
    /// message: the one thing about it the server gets to know. Nothing,
    /// for what changes another message or makes no noise.
    pub fn notify(&self) -> Option<Notify> {
        match self.body {
            Body::Text { .. }
            | Body::File { .. }
            | Body::Voice { .. }
            | Body::Sticker { .. }
            | Body::Poll { .. }
            | Body::Event(_)
            | Body::EventUpdate { .. }
            | Body::EventCancel { .. } => Some(Notify::Message),
            Body::Trillo => Some(Notify::Trillo),
            Body::Call { video: false } => Some(Notify::Call),
            Body::Call { video: true } => Some(Notify::VideoCall),
            Body::Vote { .. }
            | Body::Reaction { .. }
            | Body::Rsvp { .. }
            | Body::Edit { .. }
            | Body::Delete { .. }
            | Body::ChatMeta { .. }
            | Body::Read { .. }
            | Body::CallLeft { .. }
            | Body::FileWanted { .. }
            | Body::FileAgain { .. }
            | Body::Unsupported => None,
        }
    }

    /// Plans, moves, calls off or answers an event.
    pub fn is_calendar(&self) -> bool {
        matches!(
            self.body,
            Body::Event(_)
                | Body::EventUpdate { .. }
                | Body::EventCancel { .. }
                | Body::Rsvp { .. }
        )
    }

    /// Whether this message shows as its own bubble (votes, reactions and
    /// edits change another message instead).
    pub fn is_visible(&self) -> bool {
        matches!(
            self.body,
            Body::Text { .. }
                | Body::File { .. }
                | Body::Voice { .. }
                | Body::Sticker { .. }
                | Body::Poll { .. }
                | Body::Trillo
                | Body::Call { .. }
                | Body::Event(_)
                | Body::ChatMeta { .. }
                | Body::Unsupported
        )
    }
}

/// A random 128-bit id in hex.
pub fn new_message_id() -> MessageId {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the OS random generator is available");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_makes_noise_is_announced_to_closed_phones() {
        let text = Body::Text {
            text: "ciao".into(),
            reply_to: None,
            forwarded_from: None,
            link: None,
        };
        assert_eq!(Content::new(text).notify(), Some(Notify::Message));
        assert_eq!(Content::new(Body::Trillo).notify(), Some(Notify::Trillo));
        assert_eq!(
            Content::new(Body::Call { video: true }).notify(),
            Some(Notify::VideoCall)
        );
        for quiet in [
            Body::Read { up_to: "m".into() },
            Body::Reaction {
                target: "m".into(),
                emoji: "👍".into(),
            },
            Body::Delete { target: "m".into() },
        ] {
            assert_eq!(Content::new(quiet).notify(), None);
        }
    }

    #[test]
    fn round_trip_and_unknown_kinds() {
        let c = Content::new(Body::Text {
            text: "ciao".into(),
            reply_to: Some("abc".into()),
            forwarded_from: None,
            link: None,
        });
        assert_eq!(Content::from_bytes(&c.to_bytes()), Some(c));

        let future = br#"{"id":"x","type":"hologram","pack":"cip"}"#;
        assert_eq!(Content::from_bytes(future).unwrap().body, Body::Unsupported);
    }

    #[test]
    fn previews() {
        let voice = Content::new(Body::Voice {
            file: FileRef {
                blob: "b".into(),
                key: vec![1],
                name: "v.ogg".into(),
                size: 3,
                mime: String::new(),
                deflate: false,
            },
            duration_ms: 75_000,
            waveform: vec![],
        });
        assert_eq!(voice.preview(), "🎤 Messaggio vocale (1:15)");
        assert!(!Content::new(Body::Trillo).preview().is_empty());

        // A sticker travels as a file and a few words; older ones without
        // the words still read.
        let sticker = br#"{"id":"s","type":"sticker","file":{"blob":"b","key":"AQ==","name":"adesivo.png","size":3}}"#;
        let sticker = Content::from_bytes(sticker).unwrap();
        assert!(matches!(&sticker.body, Body::Sticker { label, .. } if label.is_empty()));
        assert_eq!(sticker.preview(), "🖼️ Adesivo");
        assert!(sticker.is_visible());
        assert_ne!(new_message_id(), new_message_id());
    }
}
