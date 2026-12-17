//! Blocking client of the Trillo server's HTTP API.
//!
//! Every call blocks: the [`crate::client::Client`] runs on its own thread
//! (in a browser, in its own worker).

use serde::{Serialize, de::DeserializeOwned};
use trillo_protocol::{TEAM_SECRET_HEADER, api::*};

use crate::http::{HttpError, Method, Request, Transport};

/// A failed request, with a message the user can read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    /// The server answered with an error status; the text comes from it.
    #[error("{message}")]
    Status { status: u16, message: String },
    /// The server could not be reached.
    #[error("server non raggiungibile: {0}")]
    Network(String),
    /// The server answered something this client does not understand.
    #[error("risposta del server non valida: {0}")]
    Invalid(String),
}

impl ApiError {
    pub fn status(&self) -> Option<u16> {
        match self {
            ApiError::Status { status, .. } => Some(*status),
            _ => None,
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// The HTTP API of one server, as one device.
#[derive(Clone)]
pub struct Api {
    base: String,
    token: Option<String>,
    http: Transport,
}

/// The longest JSON answer this client reads.
const JSON_LIMIT: usize = 16 * 1024 * 1024;
const JSON: &str = "application/json";

impl Api {
    /// `base` is the server address, such as `https://trillo.example.workers.dev`.
    pub fn new(base: &str, token: Option<String>) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            token,
            http: Transport::new(),
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// The WebSocket address for live events.
    pub fn socket_url(&self) -> String {
        let ws = if let Some(rest) = self.base.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.base.clone()
        };
        format!("{ws}{SOCKET_PATH}")
    }

    /// Creates the account of this device. Needs the team code.
    pub fn register(
        &mut self,
        team_secret: &str,
        req: &RegisterRequest,
    ) -> ApiResult<RegisterResponse> {
        let body = encode(req)?;
        let res = self.call(
            Method::Post,
            REGISTER_PATH,
            &[(TEAM_SECRET_HEADER, team_secret)],
            Some((JSON, &body)),
            JSON_LIMIT,
        )?;
        let out: RegisterResponse = decode(&res)?;
        self.token = Some(out.token.clone());
        Ok(out)
    }

    /// Asks the server whether it is there. Needs no account.
    pub fn health(&self) -> ApiResult<()> {
        self.call(Method::Get, "/health", &[], None, 1024)
            .map(|_| ())
    }

    pub fn users(&self) -> ApiResult<Vec<UserInfo>> {
        self.get(USERS_PATH)
    }

    pub fn update_me(&self, update: &UpdateMe) -> ApiResult<UserInfo> {
        self.json(Method::Put, ME_PATH, update)
    }

    pub fn upload_key_packages(&self, body: &UploadKeyPackages) -> ApiResult<KeyPackageCount> {
        self.post(KEY_PACKAGES_PATH, body)
    }

    pub fn key_package_count(&self) -> ApiResult<KeyPackageCount> {
        self.get(KEY_PACKAGES_PATH)
    }

    /// One key package for every device of `user_ids` (but the one asking)
    /// and for each of `device_ids`.
    pub fn claim_key_packages(
        &self,
        user_ids: Vec<UserId>,
        device_ids: Vec<DeviceId>,
    ) -> ApiResult<ClaimedKeyPackages> {
        self.post(
            CLAIM_KEY_PACKAGES_PATH,
            &ClaimKeyPackages {
                user_ids,
                device_ids,
            },
        )
    }

    // ---- one more device for this account ----------------------------------

    pub fn create_link(&self) -> ApiResult<LinkCreated> {
        self.post(LINKS_PATH, &serde_json::json!({}))
    }

    pub fn link_state(&self, link: &str) -> ApiResult<LinkState> {
        self.get(&link_path(link))
    }

    pub fn confirm_link(&self, link: &str, accept: bool) -> ApiResult<LinkAnswered> {
        self.post(&link_confirm_path(link), &ConfirmLink { accept })
    }

    /// Asked by the device that wants in: it has no token yet.
    pub fn claim_link(&self, link: &str, claim: &ClaimLink) -> ApiResult<()> {
        let body = encode(claim)?;
        self.call(
            Method::Post,
            &link_claim_path(link),
            &[],
            Some((JSON, &body)),
            JSON_LIMIT,
        )?;
        Ok(())
    }

    /// Asked by the device that wants in: it has no token yet.
    pub fn collect_link(&self, link: &str, claim_secret: &[u8]) -> ApiResult<LinkOutcome> {
        let body = encode(&CollectLink {
            claim_secret: claim_secret.to_vec(),
        })?;
        decode(&self.call(
            Method::Post,
            &link_result_path(link),
            &[],
            Some((JSON, &body)),
            JSON_LIMIT,
        )?)
    }

    pub fn devices(&self) -> ApiResult<Vec<DeviceInfo>> {
        self.get(DEVICES_PATH)
    }

    /// The key a browser subscribes to notifications with.
    pub fn push_key(&self) -> ApiResult<PushKey> {
        self.get(PUSH_PATH)
    }

    /// Where this device wants its notifications.
    pub fn subscribe_push(&self, subscription: &PushSubscription) -> ApiResult<()> {
        let body = encode(subscription)?;
        self.authed(Method::Put, PUSH_PATH, Some((JSON, &body)), JSON_LIMIT)?;
        Ok(())
    }

    /// No more notifications for this device.
    pub fn unsubscribe_push(&self) -> ApiResult<()> {
        self.authed(Method::Delete, PUSH_PATH, None, JSON_LIMIT)?;
        Ok(())
    }

    pub fn remove_device(&self, device: &str) -> ApiResult<()> {
        self.authed(Method::Delete, &device_path(device), None, JSON_LIMIT)?;
        Ok(())
    }

    /// Leaves the sealed chat history for another device of this account.
    pub fn leave_history(&self, device: &str, sealed: &[u8]) -> ApiResult<()> {
        self.authed(
            Method::Put,
            &device_history_path(device),
            Some(("application/octet-stream", sealed)),
            JSON_LIMIT,
        )?;
        Ok(())
    }

    /// The sealed chat history left for this device, if it is there yet.
    pub fn waiting_history(&self) -> ApiResult<Option<Vec<u8>>> {
        match self.authed(Method::Get, HISTORY_PATH, None, MAX_BLOB_SIZE + 1024) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.status() == Some(404) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Tells the server it can forget the history left for this device.
    pub fn forget_history(&self) -> ApiResult<()> {
        self.authed(Method::Delete, HISTORY_PATH, None, JSON_LIMIT)?;
        Ok(())
    }

    /// A one-time ticket for [`Api::socket_url`], for where a WebSocket
    /// cannot carry the token in a header.
    pub fn socket_ticket(&self) -> ApiResult<SocketTicket> {
        self.post(SOCKET_TICKET_PATH, &serde_json::json!({}))
    }

    /// What the page at `url` says about itself, read by the server. Only
    /// the phone asks: a browser cannot read other sites.
    pub fn page_preview(&self, url: &str) -> ApiResult<PagePreview> {
        let mut query = String::new();
        for b in url.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                query.push(b as char);
            } else {
                query.push_str(&format!("%{b:02X}"));
            }
        }
        self.get(&format!("{PREVIEW_PATH}?url={query}"))
    }

    pub fn create_chat(&self, kind: ChatKind) -> ApiResult<ChatInfo> {
        self.post(CHATS_PATH, &CreateChat { kind })
    }

    pub fn chats(&self) -> ApiResult<Vec<ChatInfo>> {
        self.get(CHATS_PATH)
    }

    /// A token to join the call of a chat (members only).
    pub fn call_token(&self, chat: &str) -> ApiResult<trillo_protocol::CallTokenResponse> {
        self.post(&chat_call_path(chat), &serde_json::json!({}))
    }

    /// Adds what this device received in a call to the month's total.
    pub fn report_call_usage(&self, report: &CallUsageReport) -> ApiResult<()> {
        let body = encode(report)?;
        self.authed(
            Method::Post,
            CALL_USAGE_PATH,
            Some((JSON, &body)),
            JSON_LIMIT,
        )?;
        Ok(())
    }

    /// This month's totals (proved with the team code, like [`Self::register`]).
    pub fn usage_totals(&self, team_secret: &str) -> ApiResult<UsageTotals> {
        let res = self.call(
            Method::Get,
            USAGE_PATH,
            &[(TEAM_SECRET_HEADER, team_secret)],
            None,
            JSON_LIMIT,
        )?;
        decode(&res)
    }

    /// Leaves a group (see [`chat_leave_path`]).
    pub fn leave_chat(&self, chat: &str) -> ApiResult<()> {
        self.authed(
            Method::Post,
            &chat_leave_path(chat),
            Some((JSON, b"{}")),
            JSON_LIMIT,
        )?;
        Ok(())
    }

    /// Deletes a group for everyone (only who created it).
    pub fn delete_chat(&self, chat: &str) -> ApiResult<()> {
        self.authed(Method::Delete, &chat_path(chat), None, JSON_LIMIT)?;
        Ok(())
    }

    /// Tells this account's other devices what was done to a chat here.
    pub fn my_chat(&self, chat: &str, change: &MyChat) -> ApiResult<()> {
        let body = encode(change)?;
        self.authed(
            Method::Post,
            &my_chat_path(chat),
            Some((JSON, &body)),
            JSON_LIMIT,
        )?;
        Ok(())
    }

    pub fn send(&self, chat: &str, msg: &SendMessage) -> ApiResult<Sent> {
        self.post(&chat_messages_path(chat), msg)
    }

    pub fn events(&self, after: u64, limit: u32) -> ApiResult<EventsPage> {
        self.get(&format!(
            "{EVENTS_PATH}?after={after}&limit={limit}&v={EVENTS_VERSION}"
        ))
    }

    pub fn upload_blob(&self, bytes: &[u8]) -> ApiResult<BlobUploaded> {
        let res = self.authed(
            Method::Post,
            BLOBS_PATH,
            Some(("application/octet-stream", bytes)),
            JSON_LIMIT,
        )?;
        decode(&res)
    }

    /// Uploads a file for the members of `chat`: the server lets it go
    /// once their computers have it (see `FILE_LIFETIME_MS`). With `device`,
    /// for that one device that asked for it again.
    pub fn upload_blob_to(
        &self,
        bytes: &[u8],
        chat: &str,
        device: Option<&str>,
    ) -> ApiResult<BlobUploaded> {
        let mut path = format!("{BLOBS_PATH}?chat={}", query_value(chat));
        if let Some(device) = device {
            path.push_str(&format!("&for={}", query_value(device)));
        }
        let res = self.authed(
            Method::Post,
            &path,
            Some(("application/octet-stream", bytes)),
            JSON_LIMIT,
        )?;
        decode(&res)
    }

    /// A file already on the server goes to one more chat (a forward).
    pub fn share_blob(&self, blob: &str, chat: &str) -> ApiResult<()> {
        self.authed(
            Method::Post,
            &format!("{}?chat={}", blob_share_path(blob), query_value(chat)),
            None,
            JSON_LIMIT,
        )?;
        Ok(())
    }

    /// This device keeps a copy of every file it receives.
    pub fn keep_files(&self) -> ApiResult<()> {
        self.authed(Method::Post, FILES_KEEPER_PATH, None, JSON_LIMIT)?;
        Ok(())
    }

    pub fn download_blob(&self, blob: &str) -> ApiResult<Vec<u8>> {
        self.authed(Method::Get, &blob_path(blob), None, MAX_BLOB_SIZE + 1024)
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> ApiResult<T> {
        decode(&self.authed(Method::Get, path, None, JSON_LIMIT)?)
    }

    fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> ApiResult<T> {
        self.json(Method::Post, path, body)
    }

    fn json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &B,
    ) -> ApiResult<T> {
        let body = encode(body)?;
        decode(&self.authed(method, path, Some((JSON, &body)), JSON_LIMIT)?)
    }

    /// A request as this device; gives back the body of a good answer.
    fn authed(
        &self,
        method: Method,
        path: &str,
        body: Option<(&str, &[u8])>,
        limit: usize,
    ) -> ApiResult<Vec<u8>> {
        let bearer = self.token.as_ref().map(|token| format!("Bearer {token}"));
        match &bearer {
            Some(bearer) => self.call(method, path, &[("authorization", bearer)], body, limit),
            None => self.call(method, path, &[], body, limit),
        }
    }

    fn call(
        &self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<(&str, &[u8])>,
        limit: usize,
    ) -> ApiResult<Vec<u8>> {
        let url = format!("{}{path}", self.base);
        let res = self
            .http
            .send(Request {
                method,
                url: &url,
                headers,
                body,
                limit,
            })
            .map_err(|e| match e {
                HttpError::Network(text) => ApiError::Network(text),
                HttpError::TooLarge => ApiError::Invalid("risposta troppo grande".into()),
            })?;
        if (200..300).contains(&res.status) {
            return Ok(res.body);
        }
        let text = String::from_utf8_lossy(&res.body);
        let message = if text.trim().is_empty() {
            format!("il server ha risposto con errore {}", res.status)
        } else {
            text.trim().to_string()
        };
        Err(ApiError::Status {
            status: res.status,
            message,
        })
    }
}

/// A value for a query string: ids are letters, digits, `_` and `-`, and
/// anything else is escaped.
fn query_value(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn encode<B: Serialize>(body: &B) -> ApiResult<Vec<u8>> {
    serde_json::to_vec(body).map_err(|e| ApiError::Invalid(e.to_string()))
}

fn decode<T: DeserializeOwned>(body: &[u8]) -> ApiResult<T> {
    serde_json::from_slice(body).map_err(|e| ApiError::Invalid(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_url_follows_the_scheme() {
        assert_eq!(
            Api::new("https://t.example.dev/", None).socket_url(),
            "wss://t.example.dev/api/v1/socket"
        );
        assert_eq!(
            Api::new("http://127.0.0.1:8787", None).socket_url(),
            "ws://127.0.0.1:8787/api/v1/socket"
        );
    }
}
