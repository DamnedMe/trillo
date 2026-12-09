//! Trillo server.
//!
//! In the prototype it only hands out short-lived LiveKit tokens, so that
//! the API secret never leaves the server. Phase 3 adds accounts, the
//! mailbox for encrypted MLS messages and encrypted files.
//!
//! Configuration (environment variables):
//! - `TRILLO_BIND`: address to listen on, default `0.0.0.0:8080`
//! - `TRILLO_TEAM_SECRET`: shared secret the clients must send
//! - `LIVEKIT_URL`: URL the clients use to reach LiveKit, e.g. `ws://192.168.1.10:7880`
//! - `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`: LiveKit credentials
//!   (`devkey` / `secret` when LiveKit runs with `--dev`)

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use livekit_token::{AccessToken, VideoGrants};
use trillo_protocol::{CALL_TOKEN_PATH, CallTokenRequest, CallTokenResponse, TEAM_SECRET_HEADER};

/// How long a call token stays valid. Joining must happen within this time.
const TOKEN_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
struct Config {
    team_secret: String,
    livekit_url: String,
    api_key: String,
    api_secret: String,
}

impl Config {
    fn from_env() -> anyhow::Result<Self> {
        let var =
            |name: &str| std::env::var(name).with_context(|| format!("variabile {name} mancante"));
        Ok(Self {
            team_secret: var("TRILLO_TEAM_SECRET")?,
            livekit_url: var("LIVEKIT_URL")?,
            api_key: var("LIVEKIT_API_KEY")?,
            api_secret: var("LIVEKIT_API_SECRET")?,
        })
    }
}

fn app(config: Config) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(CALL_TOKEN_PATH, post(call_token))
        .with_state(Arc::new(config))
}

fn valid_name(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
}

async fn call_token(
    State(config): State<Arc<Config>>,
    headers: HeaderMap,
    Json(req): Json<CallTokenRequest>,
) -> Result<Json<CallTokenResponse>, (StatusCode, &'static str)> {
    let secret = headers
        .get(TEAM_SECRET_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !constant_time_eq(secret.as_bytes(), config.team_secret.as_bytes()) {
        return Err((StatusCode::UNAUTHORIZED, "codice del team non valido"));
    }
    if !valid_name(&req.room, 64)
        || !valid_name(&req.identity, 64)
        || !valid_name(&req.display_name, 80)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "stanza, identità o nome non validi",
        ));
    }
    let token = AccessToken::with_api_key(&config.api_key, &config.api_secret)
        .with_identity(&req.identity)
        .with_name(&req.display_name)
        .with_ttl(TOKEN_TTL)
        .with_grants(VideoGrants {
            room_join: true,
            room: req.room.clone(),
            can_publish: Some(true),
            can_subscribe: Some(true),
            ..Default::default()
        })
        .to_jwt()
        .map_err(|e| {
            tracing::error!("token LiveKit non creato: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "token non creato")
        })?;
    tracing::info!(room = %req.room, identity = %req.identity, "token di chiamata rilasciato");
    Ok(Json(CallTokenResponse {
        url: config.livekit_url.clone(),
        token,
    }))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config = Config::from_env()?;
    let bind: SocketAddr = std::env::var("TRILLO_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8080".into())
        .parse()
        .context("TRILLO_BIND non valido")?;
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!("trillo-server in ascolto su {bind}");
    axum::serve(listener, app(config))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

/// Ctrl+C, or SIGTERM when Docker or systemd stops the service.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
    tracing::info!("arresto in corso");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn config() -> Config {
        Config {
            team_secret: "s3greto".into(),
            livekit_url: "ws://localhost:7880".into(),
            api_key: "devkey".into(),
            api_secret: "secret-that-is-long-enough-for-hs256".into(),
        }
    }

    fn request(secret: &str, body: &str) -> Request<Body> {
        Request::post(CALL_TOKEN_PATH)
            .header("content-type", "application/json")
            .header(TEAM_SECRET_HEADER, secret)
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    const BODY: &str = r#"{"room":"team","identity":"luca","display_name":"Luca Moretti"}"#;

    #[tokio::test]
    async fn wrong_secret_is_rejected() {
        let res = app(config())
            .oneshot(request("sbagliato", BODY))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn right_secret_gets_a_token_for_the_room() {
        let res = app(config())
            .oneshot(request("s3greto", BODY))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: CallTokenResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.url, "ws://localhost:7880");
        assert_eq!(body.token.split('.').count(), 3, "a JWT has three parts");
    }

    #[tokio::test]
    async fn empty_room_is_rejected() {
        let body = r#"{"room":" ","identity":"luca","display_name":"Luca"}"#;
        let res = app(config())
            .oneshot(request("s3greto", body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}
