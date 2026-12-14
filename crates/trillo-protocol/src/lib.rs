//! Types shared by the Trillo client and server.
//!
//! Everything that crosses the network lives here, so that client and server
//! can never disagree on a field name. Keep this crate free of I/O.

use serde::{Deserialize, Serialize};

pub mod api;
pub mod links;

/// Version of the client/server protocol. Bump it on any breaking change.
pub const PROTOCOL_VERSION: u32 = 2;

/// HTTP header that carries the team secret while accounts do not exist yet.
pub const TEAM_SECRET_HEADER: &str = "x-trillo-team-secret";

/// One trillo a minute per person in each chat: the app waits this long
/// after one, and the server refuses another one sent sooner.
pub const TRILLO_INTERVAL_MS: i64 = 60_000;

/// Path of the endpoint that hands out call tokens.
pub const CALL_TOKEN_PATH: &str = "/api/v1/call-token";

/// Request for a token to join a call room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallTokenRequest {
    /// Room to join, for example the id of a conversation.
    pub room: String,
    /// Stable id of the person on this device.
    pub identity: String,
    /// Name shown to the other participants.
    pub display_name: String,
}

/// Answer to [`CallTokenRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallTokenResponse {
    /// WebSocket URL of the media server (LiveKit).
    pub url: String,
    /// Short-lived token valid for one room only.
    pub token: String,
}

/// Presence chosen by the person (never inferred only from activity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    /// Follows activity: available when active, away when idle.
    #[default]
    Automatic,
    Available,
    Busy,
    DoNotDisturb,
    Away,
    Invisible,
}

impl Presence {
    /// Whether a trillo (nudge) may play sound and shake the window.
    pub fn accepts_trillo(self) -> bool {
        !matches!(self, Presence::DoNotDisturb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_request_round_trips_as_json() {
        let req = CallTokenRequest {
            room: "team-prodotto".into(),
            identity: "luca".into(),
            display_name: "Luca Moretti".into(),
        };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(
            serde_json::from_str::<CallTokenRequest>(&json).unwrap(),
            req
        );
    }

    #[test]
    fn a_photo_is_removed_with_null_and_kept_when_missing() {
        use crate::api::UpdateMe;
        let remove = UpdateMe {
            avatar: Some(None),
            ..Default::default()
        };
        let wire = serde_json::to_string(&remove).unwrap();
        assert_eq!(wire, r#"{"avatar":null}"#);
        assert_eq!(serde_json::from_str::<UpdateMe>(&wire).unwrap(), remove);
        let keep: UpdateMe = serde_json::from_str(r#"{"status_text":"x"}"#).unwrap();
        assert_eq!(keep.avatar, None);
        let set: UpdateMe = serde_json::from_str(r#"{"avatar":"b_1"}"#).unwrap();
        assert_eq!(set.avatar, Some(Some("b_1".into())));
    }

    #[test]
    fn presence_uses_snake_case_on_the_wire() {
        let json = serde_json::to_string(&Presence::DoNotDisturb).unwrap();
        assert_eq!(json, "\"do_not_disturb\"");
        assert!(!Presence::DoNotDisturb.accepts_trillo());
        assert!(Presence::Busy.accepts_trillo());
    }
}
