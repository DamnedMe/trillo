//! Trillo server on Cloudflare Workers.
//!
//! Same API as `trillo-server`, without a machine to look after: Cloudflare
//! runs it on demand, free up to 100,000 requests a day. Calls themselves go
//! through LiveKit Cloud; this Worker only hands out short-lived tokens so the
//! LiveKit API secret never reaches the clients.
//!
//! Settings (see `wrangler.toml` and `deploy/cloudflare.md`):
//! - `LIVEKIT_URL` (plain variable): e.g. `wss://trillo-abc123.livekit.cloud`
//! - `TRILLO_TEAM_SECRET`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET` (secrets)
//!
//! The chat (phase 3) lives in the `Team` Durable Object, see `team.rs`.

#![cfg(target_arch = "wasm32")]

mod team;

use trillo_protocol::{CALL_TOKEN_PATH, CallTokenRequest, TEAM_SECRET_HEADER};
use worker::{Context, Date, Env, Request, Response, Result, RouteContext, Router, event};

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let path = req.path();
    if path.starts_with("/api/v1/") && path != CALL_TOKEN_PATH {
        // Accounts, chats, events and files live in the team's Durable Object.
        return env
            .durable_object("TEAM")?
            .get_by_name("team")?
            .fetch_with_request(req)
            .await;
    }
    if path == trillo_update::ASSET_LINKS_PATH {
        return asset_links(&env);
    }
    Router::new()
        .get("/health", |_, _| Response::ok("ok"))
        .post_async(CALL_TOKEN_PATH, call_token)
        .run(req, env)
        .await
}

/// `GET /.well-known/assetlinks.json`: the Android app this server vouches
/// for, by the fingerprint of the certificate CI signs it with
/// (`TRILLO_APK_FINGERPRINT`, set at deploy). Without one there is no app
/// to vouch for.
fn asset_links(env: &Env) -> Result<Response> {
    let fingerprint = env
        .var("TRILLO_APK_FINGERPRINT")
        .map(|v| v.to_string())
        .unwrap_or_default();
    let fingerprint = fingerprint.trim();
    if !trillo_update::is_fingerprint(fingerprint) {
        return Response::error("nessuna app per Android su questo server", 404);
    }
    Response::from_json(&trillo_update::asset_links(fingerprint))
}

async fn call_token(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let config = match config(&ctx.env) {
        Ok(config) => config,
        Err(missing) => {
            console_error(&format!("impostazione mancante: {missing}"));
            return Response::error("server non configurato", 500);
        }
    };
    let secret = req.headers().get(TEAM_SECRET_HEADER)?.unwrap_or_default();
    let Ok(body) = req.json::<CallTokenRequest>().await else {
        return Response::error("richiesta non valida", 400);
    };
    let now = Date::now().as_millis() / 1000;
    match trillo_tokens::issue(&config, &secret, &body, now) {
        Ok(res) => Response::from_json(&res),
        Err(refusal) => Response::error(refusal.message, refusal.status),
    }
}

/// Reads the settings on each request: Workers have no startup hook, and
/// reading four bindings costs microseconds.
pub(crate) fn config(env: &Env) -> std::result::Result<trillo_tokens::Config, &'static str> {
    let secret = |name: &'static str| env.secret(name).map(|s| s.to_string()).map_err(|_| name);
    Ok(trillo_tokens::Config {
        team_secret: secret("TRILLO_TEAM_SECRET")?,
        livekit_url: env
            .var("LIVEKIT_URL")
            .map(|v| v.to_string())
            .map_err(|_| "LIVEKIT_URL")?,
        api_key: secret("LIVEKIT_API_KEY")?,
        api_secret: secret("LIVEKIT_API_SECRET")?,
    })
}

fn console_error(msg: &str) {
    worker::console_error!("{msg}");
}
