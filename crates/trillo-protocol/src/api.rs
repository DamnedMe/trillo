//! The chat API (phase 3): accounts, directory, MLS key packages,
//! conversations, the event log and encrypted files.
//!
//! The server is a delivery service: it orders and stores MLS messages it
//! cannot read, and knows only who is in which conversation (to route them).
//!
//! Every endpoint except [`REGISTER_PATH`] takes `Authorization: Bearer TOKEN`
//! with the token returned at registration. Binary fields travel as base64.

use serde::{Deserialize, Serialize};

use crate::Presence;

pub type UserId = String;
pub type DeviceId = String;
pub type ChatId = String;
pub type BlobId = String;

/// `POST`: creates a person and their first device. Needs the team secret
/// header instead of a token.
pub const REGISTER_PATH: &str = "/api/v1/register";
/// `GET`: everyone in the team. `PUT` on [`ME_PATH`] changes your own entry.
pub const USERS_PATH: &str = "/api/v1/users";
pub const ME_PATH: &str = "/api/v1/me";
/// `POST` [`UploadKeyPackages`] for your device.
pub const KEY_PACKAGES_PATH: &str = "/api/v1/key-packages";
/// `POST` [`ClaimKeyPackages`]: one key package per device of each person.
pub const CLAIM_KEY_PACKAGES_PATH: &str = "/api/v1/key-packages/claim";
/// `POST` [`CreateChat`]. Messages go to `/api/v1/chats/{id}/messages`.
pub const CHATS_PATH: &str = "/api/v1/chats";
/// `GET ?after=SEQ&limit=N`: events after a cursor, see [`EventsPage`].
pub const EVENTS_PATH: &str = "/api/v1/events";
/// WebSocket: the server pushes every new [`Event`] for you as JSON text.
pub const SOCKET_PATH: &str = "/api/v1/socket";
/// `POST` raw encrypted bytes, `GET /api/v1/blobs/{id}` to download.
pub const BLOBS_PATH: &str = "/api/v1/blobs";

/// Largest encrypted file the server accepts, in bytes.
pub const MAX_BLOB_SIZE: usize = 50 * 1024 * 1024;

pub fn chat_messages_path(chat: &str) -> String {
    format!("{CHATS_PATH}/{chat}/messages")
}

/// `POST`: a token to join the call of a chat, for its members only. The
/// answer is a [`crate::CallTokenResponse`]; the room is the chat id.
pub fn chat_call_path(chat: &str) -> String {
    format!("{CHATS_PATH}/{chat}/call")
}

pub fn blob_path(blob: &str) -> String {
    format!("{BLOBS_PATH}/{blob}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterRequest {
    pub display_name: String,
    /// E.g. "PC di Luca", shown in the device list.
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterResponse {
    pub user_id: UserId,
    pub device_id: DeviceId,
    /// Secret for `Authorization: Bearer`. The server keeps only its hash.
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserInfo {
    pub user_id: UserId,
    pub display_name: String,
    pub presence: Presence,
    #[serde(default)]
    pub status_text: String,
    #[serde(default)]
    pub avatar: Option<BlobId>,
    pub devices: Vec<DeviceId>,
}

/// Changes to your own entry; missing fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateMe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence: Option<Presence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    /// `Some(None)` removes the photo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Option<BlobId>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadKeyPackages {
    /// Serialized MLS key packages, each used once.
    #[serde(with = "b64_vec")]
    pub key_packages: Vec<Vec<u8>>,
    /// Handed out when the others run out; never deleted.
    #[serde(default, with = "b64_opt")]
    pub last_resort: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPackageCount {
    /// One-time key packages left for your device. Upload more below 5.
    pub remaining: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimKeyPackages {
    pub user_ids: Vec<UserId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKeyPackage {
    pub user_id: UserId,
    pub device_id: DeviceId,
    #[serde(with = "b64")]
    pub key_package: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedKeyPackages {
    pub packages: Vec<DeviceKeyPackage>,
    /// Devices with no key package at all: they cannot be added yet.
    pub missing: Vec<DeviceId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    /// Two people.
    Direct,
    Group,
    /// Everybody on the server, one per server. The first person to sign in
    /// creates it; members' clients add newcomers by themselves, so the team
    /// shares MLS keys (and a call key) without anyone typing a secret.
    Team,
}

/// Creates an empty conversation with only you in it. The others join
/// through the first MLS commit (see [`SendMessage::add_members`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateChat {
    pub kind: ChatKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatInfo {
    pub chat_id: ChatId,
    pub kind: ChatKind,
    pub members: Vec<UserId>,
    /// Number of commits accepted so far (the MLS epoch the server expects).
    pub epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    /// Encrypted content (text, file, poll, trillo...).
    Application,
    /// Changes the group: accepted only if `epoch` is the current one.
    Commit,
    Proposal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendMessage {
    pub kind: MessageKind,
    /// Epoch the message was created in. For a commit it must match
    /// [`ChatInfo::epoch`], otherwise the server answers 409 and the client
    /// catches up and retries.
    pub epoch: u64,
    #[serde(with = "b64")]
    pub payload: Vec<u8>,
    /// MLS Welcome for the devices added by this commit.
    #[serde(default, with = "b64_opt", skip_serializing_if = "Option::is_none")]
    pub welcome: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub welcome_to: Vec<DeviceId>,
    /// Membership changes made by this commit, so the server routes the
    /// following messages to the right people.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_members: Vec<UserId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_members: Vec<UserId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub seq: u64,
    pub epoch: u64,
}

/// One entry of the server's ordered log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Position in the log; fetch with `after` = the last one you saw.
    pub seq: u64,
    /// Milliseconds since 1970, server time.
    pub at: i64,
    pub sender_user: UserId,
    pub sender_device: DeviceId,
    #[serde(flatten)]
    pub body: EventBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventBody {
    /// An MLS message in a conversation you are in.
    Message {
        chat_id: ChatId,
        kind: MessageKind,
        epoch: u64,
        #[serde(with = "b64")]
        payload: Vec<u8>,
    },
    /// You were added to a conversation: join it with this MLS Welcome.
    Welcome {
        chat_id: ChatId,
        kind: ChatKind,
        #[serde(with = "b64")]
        payload: Vec<u8>,
    },
    /// Somebody's name, presence or photo changed (or a new colleague).
    User { user: UserInfo },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsPage {
    pub events: Vec<Event>,
    /// More events are waiting after the last one.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobUploaded {
    pub blob_id: BlobId,
    pub size: u64,
}

/// Base64 (standard alphabet, padded) for `Vec<u8>` fields.
pub mod b64 {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

mod b64_opt {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => super::b64::serialize(b, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        #[derive(Deserialize)]
        struct Wrap(#[serde(with = "super::b64")] Vec<u8>);
        Ok(Option::<Wrap>::deserialize(d)?.map(|w| w.0))
    }
}

mod b64_vec {
    use serde::ser::SerializeSeq;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(items: &[Vec<u8>], s: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct Wrap<'a>(#[serde(with = "super::b64")] &'a Vec<u8>);
        let mut seq = s.serialize_seq(Some(items.len()))?;
        for item in items {
            seq.serialize_element(&Wrap(item))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<u8>>, D::Error> {
        #[derive(Deserialize)]
        struct Wrap(#[serde(with = "super::b64")] Vec<u8>);
        Ok(Vec::<Wrap>::deserialize(d)?
            .into_iter()
            .map(|w| w.0)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_carry_binary_as_base64_and_a_type_tag() {
        let event = Event {
            seq: 7,
            at: 1_800_000_000_000,
            sender_user: "u_1".into(),
            sender_device: "d_1".into(),
            body: EventBody::Message {
                chat_id: "c_1".into(),
                kind: MessageKind::Application,
                epoch: 2,
                payload: vec![0, 255, 7],
            },
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains(r#""type":"message""#), "{json}");
        assert!(json.contains(r#""payload":"AP8H""#), "{json}");
        assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), event);
    }

    #[test]
    fn optional_welcome_is_left_out_when_absent() {
        let msg = SendMessage {
            kind: MessageKind::Application,
            epoch: 1,
            payload: vec![1],
            welcome: None,
            welcome_to: vec![],
            add_members: vec![],
            remove_members: vec![],
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(!json.contains("welcome"), "{json}");
        assert_eq!(serde_json::from_str::<SendMessage>(&json).unwrap(), msg);
        let with = SendMessage {
            welcome: Some(vec![9, 9]),
            welcome_to: vec!["d_2".into()],
            ..msg
        };
        let json = serde_json::to_string(&with).unwrap();
        assert_eq!(serde_json::from_str::<SendMessage>(&json).unwrap(), with);
    }

    #[test]
    fn key_package_lists_round_trip() {
        let up = UploadKeyPackages {
            key_packages: vec![vec![1, 2], vec![3]],
            last_resort: Some(vec![4]),
        };
        let json = serde_json::to_string(&up).unwrap();
        assert_eq!(
            serde_json::from_str::<UploadKeyPackages>(&json).unwrap(),
            up
        );
    }
}
