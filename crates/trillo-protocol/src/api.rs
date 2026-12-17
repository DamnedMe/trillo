//! The chat API (phase 3): accounts, directory, MLS key packages,
//! conversations, the event log and encrypted files.
//!
//! The server is a delivery service: it orders and stores MLS messages it
//! cannot read, and knows only who is in which conversation (to route them).
//!
//! Every endpoint except [`REGISTER_PATH`] and the two a device not yet
//! linked uses ([`link_claim_path`], [`link_result_path`]) takes
//! `Authorization: Bearer TOKEN` with the token returned at registration.
//! Binary fields travel as base64.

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
/// A program sends its token in the `Authorization` header; a browser, which
/// cannot set headers on a WebSocket, adds `?ticket=` from
/// [`SOCKET_TICKET_PATH`].
pub const SOCKET_PATH: &str = "/api/v1/socket";
/// `POST`: a [`SocketTicket`], good for one connection made within
/// [`SOCKET_TICKET_LIFETIME_MS`]. So the token never travels in an address.
pub const SOCKET_TICKET_PATH: &str = "/api/v1/socket/ticket";
pub const SOCKET_TICKET_LIFETIME_MS: i64 = 60 * 1000;
/// `POST` raw encrypted bytes, `GET /api/v1/blobs/{id}` to download.
pub const BLOBS_PATH: &str = "/api/v1/blobs";
/// `POST` (signed in, no body): this device keeps a copy of every file it
/// receives, so the server may let a file go once such devices have it.
pub const FILES_KEEPER_PATH: &str = "/api/v1/files/keeper";
/// How long a file sent in a chat stays on the server at most: `POST
/// /api/v1/blobs?chat={id}`. Sooner, once every computer of the chat's
/// members downloaded it. Without `chat` a file stays (photos, stickers).
pub const FILE_LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How long a file uploaded again for one device stays at most: `POST
/// /api/v1/blobs?chat={id}&for={device}`.
pub const RESENT_FILE_LIFETIME_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// A page read by the server for a phone: `?url=` the address (see [`PagePreview`]).
pub const PREVIEW_PATH: &str = "/api/v1/preview";

/// `POST` (signed in): asks to link one more device to your account, see
/// [`LinkCreated`]. The steps that follow are under `/api/v1/links/{id}`.
pub const LINKS_PATH: &str = "/api/v1/links";
/// `GET`: the devices of your account, see [`DeviceInfo`].
/// `DELETE /api/v1/devices/{id}` signs one out for good.
pub const DEVICES_PATH: &str = "/api/v1/devices";
/// How long a link request stays open, in milliseconds.
pub const LINK_LIFETIME_MS: i64 = 5 * 60 * 1000;
/// The chat history that the computer leaves for a device it has just let
/// in, as sealed bytes the server cannot read: `GET` them (404 while there
/// is none), then `DELETE` them. Only the device they are for can.
/// The computer leaves them with `PUT /api/v1/devices/{id}/history`.
pub const HISTORY_PATH: &str = "/api/v1/history";
/// How long a history nobody collected is kept, in milliseconds.
pub const HISTORY_LIFETIME_MS: i64 = 24 * 3600 * 1000;

/// A phone's notifications (web push). `GET`: the key a browser subscribes
/// with ([`PushKey`]). `PUT`: this device's subscription
/// ([`PushSubscription`]). `DELETE`: no more notifications for this device.
pub const PUSH_PATH: &str = "/api/v1/push";
/// The most conversations one device may keep silenced on the server.
pub const MAX_PUSH_MUTED: usize = 500;

/// `POST` (signed in): what this device received from the call server
/// since its last report, see [`CallUsageReport`]. The server adds it to the
/// month's total, so the team learns in time when LiveKit Cloud's free
/// monthly allowance is running out (its own usage figures are not readable
/// on the free plan).
pub const CALL_USAGE_PATH: &str = "/api/v1/calls/usage";
/// `GET` with the team code in the header [`crate::TEAM_SECRET_HEADER`]:
/// this month's totals, see [`UsageTotals`]. Read once a day by CI.
pub const USAGE_PATH: &str = "/api/v1/usage";
/// Most bytes one report may add: a minute of a big call is ~20 MB, this
/// leaves room for a device that reports late and stops a broken one.
pub const MAX_USAGE_BYTES: u64 = 2_000_000_000;
/// Most seconds one report may add.
pub const MAX_USAGE_SECONDS: u64 = 3600;

/// Largest encrypted file the server accepts, in bytes.
pub const MAX_BLOB_SIZE: usize = 50 * 1024 * 1024;
/// Largest profile photo: the apps send a small square picture.
pub const MAX_PHOTO_SIZE: usize = 512 * 1024;

/// The month a usage report counts for: `YYYY-MM` of a Unix time in
/// milliseconds, UTC.
pub fn usage_month(ms: i64) -> String {
    // Days to civil date, after Howard Hinnant's `civil_from_days`.
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}")
}

pub fn chat_messages_path(chat: &str) -> String {
    format!("{CHATS_PATH}/{chat}/messages")
}

/// `POST`: a token to join the call of a chat, for its members only. The
/// answer is a [`crate::CallTokenResponse`]; the room is the chat id.
pub fn chat_call_path(chat: &str) -> String {
    format!("{CHATS_PATH}/{chat}/call")
}

/// `POST`, no body: leave a group (not the team, not a chat for two). The
/// server takes you out at once and tells the others with
/// [`EventBody::Left`]; one of them then commits your removal from the MLS
/// group.
pub fn chat_leave_path(chat: &str) -> String {
    format!("{CHATS_PATH}/{chat}/leave")
}

/// `DELETE` on a chat: deletes a group for everyone, only for the person
/// who created it (never the team). Its members are told with
/// [`EventBody::ChatDeleted`] and the server forgets its messages.
pub fn chat_path(chat: &str) -> String {
    format!("{CHATS_PATH}/{chat}")
}

/// `POST` [`MyChat`]: archived, cleared or one message deleted on one of
/// your devices, to be done on the others too. Nobody else is told.
pub fn my_chat_path(chat: &str) -> String {
    format!("{ME_PATH}/chats/{chat}")
}

/// What the events page understands, sent as `v` with [`EVENTS_PATH`]: a
/// device that sends less does not get [`EventBody::Left`],
/// [`EventBody::ChatDeleted`] and [`EventBody::MyChat`], which it could
/// not read.
pub const EVENTS_VERSION: u32 = 2;

pub fn blob_path(blob: &str) -> String {
    format!("{BLOBS_PATH}/{blob}")
}

/// `POST` (signed in, `?chat={id}`): a file on the server is sent to one
/// more chat (a forward). 404 when it is gone: upload it again.
pub fn blob_share_path(blob: &str) -> String {
    format!("{BLOBS_PATH}/{blob}/share")
}

/// `GET` (signed in, the account that opened it): a [`LinkState`].
pub fn link_path(link: &str) -> String {
    format!("{LINKS_PATH}/{link}")
}

/// `POST` [`ClaimLink`], without a token: the new device says "it is me".
pub fn link_claim_path(link: &str) -> String {
    format!("{LINKS_PATH}/{link}/claim")
}

/// `POST` [`ConfirmLink`] (signed in, the account that opened it).
pub fn link_confirm_path(link: &str) -> String {
    format!("{LINKS_PATH}/{link}/confirm")
}

/// `POST` [`CollectLink`], without a token: the new device collects its
/// account once the link is confirmed, see [`LinkOutcome`].
pub fn link_result_path(link: &str) -> String {
    format!("{LINKS_PATH}/{link}/result")
}

pub fn device_path(device: &str) -> String {
    format!("{DEVICES_PATH}/{device}")
}

/// `PUT` sealed bytes (signed in, another device of the same account): the
/// chat history for that device, see [`HISTORY_PATH`].
pub fn device_history_path(device: &str) -> String {
    format!("{DEVICES_PATH}/{device}/history")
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
    /// `Some(None)` removes the photo (`"avatar": null` on the wire; a
    /// missing field leaves it as it is).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub avatar: Option<Option<BlobId>>,
}

/// A field that is there, even as `null`, is `Some`: serde's default would
/// read `null` as missing.
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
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

/// Body of `POST` [`CALL_USAGE_PATH`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallUsageReport {
    /// Bytes received from the call server (all that LiveKit counts as
    /// data transfer: it bills what leaves its servers, toward the devices).
    pub bytes: u64,
    /// Seconds this device was in a call (LiveKit counts participant minutes).
    pub seconds: u64,
}

/// Answer to `GET` [`USAGE_PATH`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    /// The calendar month, UTC, e.g. `2026-12`.
    pub month: String,
    /// Bytes devices received from calls this month.
    pub call_bytes: u64,
    /// Seconds spent in calls this month, summed over devices.
    pub call_seconds: u64,
    /// Size of the team's database (chats, files, installers), in bytes.
    pub storage_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPackageCount {
    /// One-time key packages left for your device. Upload more below 5.
    pub remaining: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimKeyPackages {
    /// One key package for every device of these people, except the
    /// device that asks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_ids: Vec<UserId>,
    /// One key package for each of these devices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub device_ids: Vec<DeviceId>,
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
// ---- linking one more device to an account ------------------------------
//
// The device already signed in opens a request and shows its id in a QR
// code, with a secret the server never sees. The new device claims the
// request and proves it knows that secret; the first device checks the
// proof, the person confirms, and the new device collects its token.
// The secret and its proofs are in `trillo_crypto::link`.

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkCreated {
    pub link_id: String,
    /// Milliseconds since 1970: after this the request is gone.
    pub expires_at: i64,
}

/// The new device's claim on a link request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimLink {
    /// E.g. "iPhone di Luca", shown before confirming and in the device list.
    pub device_name: String,
    /// SHA-256 of a secret only the new device knows: with that secret it
    /// collects the account afterwards.
    #[serde(with = "b64")]
    pub claim_hash: Vec<u8>,
    /// Shows that the claimer read the QR code. Only the device that opened
    /// the request can check it; the server stores and forwards it.
    #[serde(with = "b64")]
    pub proof: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    /// Nobody scanned the code yet.
    Open,
    /// A device claimed it and waits for the answer.
    Claimed,
    Confirmed,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkState {
    pub status: LinkStatus,
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmLink {
    pub accept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketTicket {
    pub ticket: String,
}

/// The answer to [`ConfirmLink`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkAnswered {
    /// The id the new device will have, when the link was accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<DeviceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectLink {
    /// The secret whose hash was in the claim.
    #[serde(with = "b64")]
    pub claim_secret: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LinkOutcome {
    /// Not answered yet: ask again in a moment.
    Pending,
    Refused,
    /// Confirmed. The token is given this once; the request is then gone.
    Ready {
        user_id: UserId,
        device_id: DeviceId,
        token: String,
    },
}

/// The most devices one account can have.
pub const MAX_DEVICES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: DeviceId,
    pub name: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<i64>,
    /// The device that is asking.
    pub current: bool,
}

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
    /// Who created it: only they may delete a group for everyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<UserId>,
}

/// Something you did to a chat on one device, for your other devices
/// (see [`my_chat_path`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyChat {
    /// Archived (true) or back among the others (false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// Deleted for me: the messages up to this event go away and the chat
    /// hides until a newer message arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleared_through: Option<u64>,
    /// Deleted for me: this one message (its id, chosen by who sent it)
    /// goes away and does not come back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<String>,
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
    /// Whether the phones that have Trillo closed should be told, and of
    /// what. The server cannot read the message, so the sender says this
    /// much in clear; nothing, for what makes no noise (a reaction, a
    /// vote, "read").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<Notify>,
}

/// What a notification is about, see [`SendMessage::notify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Notify {
    Message,
    Trillo,
    Call,
    VideoCall,
    /// A kind this server does not know yet: told as a message.
    #[serde(other)]
    Other,
}

/// The key a browser subscribes to notifications with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushKey {
    /// The server's public key (P-256, uncompressed, `base64url`): the
    /// `applicationServerKey` of `PushManager.subscribe`.
    pub key: String,
}

/// Where a device wants its notifications: what its browser's
/// `PushManager.subscribe` gave, as its `toJSON` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscription {
    /// The address at the browser's push service.
    pub endpoint: String,
    /// The browser's public key and secret (`base64url`), with which the
    /// server seals each notification: the push service cannot read them.
    pub p256dh: String,
    pub auth: String,
    /// Conversations this device has silenced: no notification for their
    /// messages (a call or a trillo still comes through).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub muted: Vec<ChatId>,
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
    /// Somebody (the sender) left a group. The server stopped sending
    /// them its messages; the members who stay commit their removal.
    Left { chat_id: ChatId },
    /// The sender, who created the group, deleted it for everyone.
    ChatDeleted { chat_id: ChatId },
    /// Another device of yours archived or cleared a chat.
    MyChat {
        chat_id: ChatId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archived: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cleared_through: Option<u64>,
        /// One message deleted for me (see [`MyChat::hidden`]); devices
        /// that do not know it yet ignore it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hidden: Option<String>,
    },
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

/// `GET /api/v1/preview?url=…`: what a page says about itself, read by the
/// server for a phone (a browser cannot read other sites). The computer
/// reads pages itself and never asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagePreview {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub site: String,
    /// The page's picture as it came (the phone makes it small), and its type.
    #[serde(default, with = "b64", skip_serializing_if = "Vec::is_empty")]
    pub image: Vec<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image_mime: String,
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
    fn usage_months_follow_the_utc_calendar() {
        assert_eq!(usage_month(0), "1970-01");
        assert_eq!(usage_month(1_798_675_200_000), "2026-12"); // 31 Dec 2026, 00:00
        assert_eq!(usage_month(1_798_761_599_999), "2026-12"); // 23:59:59.999
        assert_eq!(usage_month(1_798_761_600_000), "2027-01");
        assert_eq!(usage_month(1_709_164_800_000), "2024-02"); // 29 Feb 2024
    }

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

    /// The server keeps the newer kinds of event from older devices by
    /// looking at how a stored body starts: the tag must come first.
    #[test]
    fn event_bodies_start_with_their_tag() {
        let bodies = [
            (
                EventBody::Welcome {
                    chat_id: "c_1".into(),
                    kind: ChatKind::Group,
                    payload: vec![1],
                },
                "welcome",
            ),
            (
                EventBody::Left {
                    chat_id: "c_1".into(),
                },
                "left",
            ),
            (
                EventBody::ChatDeleted {
                    chat_id: "c_1".into(),
                },
                "chat_deleted",
            ),
            (
                EventBody::MyChat {
                    chat_id: "c_1".into(),
                    archived: Some(true),
                    cleared_through: None,
                    hidden: Some("m_1".into()),
                },
                "my_chat",
            ),
        ];
        for (body, tag) in bodies {
            let json = serde_json::to_string(&body).unwrap();
            assert!(json.starts_with(&format!(r#"{{"type":"{tag}""#)), "{json}");
            assert_eq!(serde_json::from_str::<EventBody>(&json).unwrap(), body);
        }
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
            notify: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(!json.contains("welcome"), "{json}");
        assert!(!json.contains("notify"), "{json}");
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
