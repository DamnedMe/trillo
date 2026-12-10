//! Call tokens for LiveKit.
//!
//! The same code answers `POST /api/v1/call-token` in `trillo-server` (local
//! development) and in `trillo-worker` (Cloudflare, production). It does no
//! I/O and never reads the clock: the caller passes the current time, because
//! `std::time::SystemTime` panics inside a Worker.
//!
//! The token is a LiveKit access token: a JWT signed with HMAC-SHA256 using
//! the LiveKit API secret. See <https://docs.livekit.io/home/get-started/authentication/>.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use sha2::Sha256;
use trillo_protocol::{CallTokenRequest, CallTokenResponse};

/// How long a call token stays valid, in seconds. Joining must happen within
/// this time; a call already in progress is not cut off when it expires.
pub const TOKEN_TTL_SECS: u64 = 10 * 60;

/// Server-side settings. Secrets never leave the server.
#[derive(Clone)]
pub struct Config {
    /// Shared secret the clients send in [`trillo_protocol::TEAM_SECRET_HEADER`].
    pub team_secret: String,
    /// URL the clients use to reach LiveKit, e.g. `wss://trillo-abc.livekit.cloud`.
    pub livekit_url: String,
    pub api_key: String,
    pub api_secret: String,
}

/// Why a request was refused. `status` is the HTTP status to answer with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub message: &'static str,
}

impl Refusal {
    const UNAUTHORIZED: Self = Self {
        status: 401,
        message: "codice del team non valido",
    };
    const BAD_REQUEST: Self = Self {
        status: 400,
        message: "stanza, identità o nome non validi",
    };
}

/// Checks the team secret and the request, then mints a token for one room.
///
/// `now_unix` is the current time in seconds since 1970.
pub fn issue(
    config: &Config,
    team_secret: &str,
    req: &CallTokenRequest,
    now_unix: u64,
) -> Result<CallTokenResponse, Refusal> {
    if !constant_time_eq(team_secret.as_bytes(), config.team_secret.as_bytes()) {
        return Err(Refusal::UNAUTHORIZED);
    }
    issue_for_member(config, req, now_unix)
}

/// Mints a token for someone the server already knows is in the room (a
/// signed-in member of the chat whose id is the room).
pub fn issue_for_member(
    config: &Config,
    req: &CallTokenRequest,
    now_unix: u64,
) -> Result<CallTokenResponse, Refusal> {
    if !valid_name(&req.room, 64)
        || !valid_name(&req.identity, 64)
        || !valid_name(&req.display_name, 80)
    {
        return Err(Refusal::BAD_REQUEST);
    }
    Ok(CallTokenResponse {
        url: config.livekit_url.clone(),
        token: livekit_jwt(&config.api_key, &config.api_secret, req, now_unix),
    })
}

fn valid_name(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Claims of a LiveKit access token (only the ones Trillo uses).
#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    sub: &'a str,
    name: &'a str,
    nbf: u64,
    exp: u64,
    video: VideoGrant<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VideoGrant<'a> {
    room_join: bool,
    room: &'a str,
    can_publish: bool,
    can_subscribe: bool,
}

fn livekit_jwt(api_key: &str, api_secret: &str, req: &CallTokenRequest, now: u64) -> String {
    let claims = Claims {
        iss: api_key,
        sub: &req.identity,
        name: &req.display_name,
        nbf: now,
        exp: now + TOKEN_TTL_SECS,
        video: VideoGrant {
            room_join: true,
            room: &req.room,
            can_publish: true,
            can_subscribe: true,
        },
    };
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&claims).expect("claims always serialize to JSON"));
    let signing_input = format!("{header}.{payload}");
    let mut mac =
        Hmac::<Sha256>::new_from_slice(api_secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(signing_input.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    format!("{signing_input}.{signature}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn config() -> Config {
        Config {
            team_secret: "s3greto".into(),
            livekit_url: "wss://trillo.livekit.cloud".into(),
            api_key: "APIkey123".into(),
            api_secret: "secret-that-is-long-enough-for-hs256".into(),
        }
    }

    fn request() -> CallTokenRequest {
        CallTokenRequest {
            room: "team".into(),
            identity: "luca".into(),
            display_name: "Luca Moretti".into(),
        }
    }

    #[test]
    fn wrong_secret_is_refused() {
        let err = issue(&config(), "sbagliato", &request(), NOW).unwrap_err();
        assert_eq!(err.status, 401);
    }

    #[test]
    fn blank_or_overlong_names_are_refused() {
        let mut req = request();
        req.room = "  ".into();
        assert_eq!(
            issue(&config(), "s3greto", &req, NOW).unwrap_err().status,
            400
        );
        let mut req = request();
        req.display_name = "x".repeat(81);
        assert_eq!(
            issue(&config(), "s3greto", &req, NOW).unwrap_err().status,
            400
        );
        let mut req = request();
        req.identity = "luca\n".into();
        assert_eq!(
            issue(&config(), "s3greto", &req, NOW).unwrap_err().status,
            400
        );
    }

    /// Our token must be one LiveKit's own SDK accepts, with the same grants
    /// the official `livekit-token` crate would put in it.
    #[test]
    fn token_is_accepted_by_the_livekit_sdk() {
        let res = issue(&config(), "s3greto", &request(), NOW).unwrap();
        assert_eq!(res.url, "wss://trillo.livekit.cloud");

        let verifier = livekit_token::TokenVerifier::with_api_key(
            "APIkey123",
            "secret-that-is-long-enough-for-hs256",
        );
        // The SDK checks expiry against the real clock, so verify a token
        // minted now rather than at the fixed test time.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let fresh = issue(&config(), "s3greto", &request(), now).unwrap();
        let claims = verifier
            .verify(&fresh.token)
            .expect("LiveKit accepts the token");
        assert_eq!(claims.sub, "luca");
        assert_eq!(claims.name, "Luca Moretti");
        assert!(claims.video.room_join);
        assert_eq!(claims.video.room, "team");
        assert_eq!(claims.video.can_publish, Some(true));
        assert_eq!(claims.video.can_subscribe, Some(true));
        assert_eq!(claims.exp - claims.nbf, TOKEN_TTL_SECS as usize);
    }

    #[test]
    fn token_from_another_secret_is_rejected_by_livekit() {
        let res = issue(&config(), "s3greto", &request(), NOW).unwrap();
        let verifier = livekit_token::TokenVerifier::with_api_key("APIkey123", "another-secret");
        assert!(verifier.verify(&res.token).is_err());
    }
}
