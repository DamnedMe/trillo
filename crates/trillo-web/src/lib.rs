//! Trillo's engine for the browser.
//!
//! The phone web app runs the same client logic as the desktop
//! ([`trillo_core::client::Client`]) compiled to WebAssembly. It lives in a
//! dedicated worker, for two reasons: the engine blocks while it talks to
//! the server and to SQLite, and the browser hands out synchronous file
//! access (which SQLite needs) only inside a worker.
//!
//! The page never calls Rust directly. It posts a JSON [`engine::Command`]
//! to the worker and gets a JSON answer back, the same way the desktop
//! window talks to its engine thread. Only three functions cross the
//! WebAssembly border: [`start`], [`selftest`] and [`Engine::call`].
//!
//! Secrets stay on this side: the device token and the MLS keys never
//! appear in an answer to the page.

#![cfg(target_arch = "wasm32")]

mod engine;
mod selftest;
mod view;

use wasm_bindgen::prelude::*;

pub use engine::Engine;

/// The folder, inside the browser's private storage, that holds the pool
/// of files SQLite works on.
const POOL_DIRECTORY: &str = ".trillo";
/// Files the pool keeps ready: two archives and their journals for the
/// account, the same again for the self-test, and room to spare.
const POOL_FILES: usize = 16;

/// Prepares the engine: call once, before anything else.
///
/// Fails when the browser cannot give this worker its private storage:
/// an old browser, a page not served over HTTPS, private browsing in some
/// browsers, or Trillo already open in another tab.
#[wasm_bindgen]
pub async fn start() -> Result<(), JsValue> {
    console_error_panic_hook::set_once();
    let config = sqlite_wasm_vfs::sahpool::OpfsSAHPoolCfgBuilder::new()
        .directory(POOL_DIRECTORY)
        .initial_capacity(POOL_FILES)
        .build();
    let pool = sqlite_wasm_vfs::sahpool::install::<sqlite_wasm_rs::WasmOsCallback>(&config, true)
        .await
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    pool.ensure_capacity(POOL_FILES)
        .await
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(())
}

/// Checks, on this very device, the parts the phone app stands on: the
/// archive, the encryption and, when `server` is given, the engine's way
/// of reaching that server. Gives back a JSON report
/// ([`selftest::Report`]). It touches only its own scratch files and sends
/// the server nothing but "are you there?".
#[wasm_bindgen]
pub fn selftest(server: Option<String>) -> String {
    serde_json::to_string(&selftest::run(server.as_deref()))
        .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}
