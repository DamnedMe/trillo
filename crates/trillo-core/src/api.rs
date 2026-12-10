//! Blocking client of the Trillo server's HTTP API.
//!
//! Every call blocks: the [`crate::client::Client`] runs on its own thread.

use std::time::Duration;

use serde::{Serialize, de::DeserializeOwned};
use trillo_protocol::{TEAM_SECRET_HEADER, api::*};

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
    agent: ureq::Agent,
}

impl Api {
    /// `base` is the server address, such as `https://trillo.example.workers.dev`.
    pub fn new(base: &str, token: Option<String>) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        Self {
            base: base.trim_end_matches('/').to_string(),
            token,
            agent,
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
        let res = self
            .agent
            .post(self.url(REGISTER_PATH))
            .header(TEAM_SECRET_HEADER, team_secret)
            .send_json(req);
        let out: RegisterResponse = read_json(res)?;
        self.token = Some(out.token.clone());
        Ok(out)
    }

    pub fn users(&self) -> ApiResult<Vec<UserInfo>> {
        self.get(USERS_PATH)
    }

    pub fn update_me(&self, update: &UpdateMe) -> ApiResult<UserInfo> {
        let res = self
            .auth(self.agent.put(self.url(ME_PATH)))
            .send_json(update);
        read_json(res)
    }

    pub fn upload_key_packages(&self, body: &UploadKeyPackages) -> ApiResult<KeyPackageCount> {
        self.post(KEY_PACKAGES_PATH, body)
    }

    pub fn key_package_count(&self) -> ApiResult<KeyPackageCount> {
        self.get(KEY_PACKAGES_PATH)
    }

    pub fn claim_key_packages(&self, user_ids: Vec<UserId>) -> ApiResult<ClaimedKeyPackages> {
        self.post(CLAIM_KEY_PACKAGES_PATH, &ClaimKeyPackages { user_ids })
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

    pub fn send(&self, chat: &str, msg: &SendMessage) -> ApiResult<Sent> {
        self.post(&chat_messages_path(chat), msg)
    }

    pub fn events(&self, after: u64, limit: u32) -> ApiResult<EventsPage> {
        self.get(&format!("{EVENTS_PATH}?after={after}&limit={limit}"))
    }

    pub fn upload_blob(&self, bytes: &[u8]) -> ApiResult<BlobUploaded> {
        let res = self
            .auth(self.agent.post(self.url(BLOBS_PATH)))
            .header("content-type", "application/octet-stream")
            .send(bytes);
        read_json(res)
    }

    pub fn download_blob(&self, blob: &str) -> ApiResult<Vec<u8>> {
        let mut res = self
            .auth(self.agent.get(self.url(&blob_path(blob))))
            .call()
            .map_err(network)?;
        check(&mut res)?;
        res.body_mut()
            .with_config()
            .limit(MAX_BLOB_SIZE as u64 + 1024)
            .read_to_vec()
            .map_err(network)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn auth<B>(&self, req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.token {
            Some(token) => req.header("authorization", format!("Bearer {token}")),
            None => req,
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> ApiResult<T> {
        read_json(self.auth(self.agent.get(self.url(path))).call())
    }

    fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> ApiResult<T> {
        read_json(self.auth(self.agent.post(self.url(path))).send_json(body))
    }
}

fn network(e: ureq::Error) -> ApiError {
    ApiError::Network(e.to_string())
}

fn check(res: &mut ureq::http::Response<ureq::Body>) -> ApiResult<()> {
    let status = res.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(());
    }
    let text = res.body_mut().read_to_string().unwrap_or_default();
    let message = if text.trim().is_empty() {
        format!("il server ha risposto con errore {status}")
    } else {
        text.trim().to_string()
    };
    Err(ApiError::Status { status, message })
}

fn read_json<T: DeserializeOwned>(
    res: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> ApiResult<T> {
    let mut res = res.map_err(network)?;
    check(&mut res)?;
    res.body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_json()
        .map_err(|e| ApiError::Invalid(e.to_string()))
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
