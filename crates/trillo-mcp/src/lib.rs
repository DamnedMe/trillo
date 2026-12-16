//! The agents' door into Trillo: a small MCP server on this computer only
//! (127.0.0.1, with a secret token), so that an AI agent (Claude Code,
//! Codex, Cursor, VS Code…) can read the chats the user allows and write in
//! them.
//!
//! Messages are end-to-end encrypted: only this device can read them, so
//! the server runs inside the desktop app, next to its engine, and every
//! read and write goes through the same [`Client`] the window uses (see
//! [`Host::run`]). Nothing leaves the computer except what the user (or a
//! window the user opened) lets the agent send.
//!
//! What an agent may do is the user's [`Policy`] (Impostazioni > Agenti):
//! which chats, whether it may write, whether each write waits for the
//! user's OK ([`Hub`] keeps those proposals and shows them in the window),
//! the calendar. See ADR 020.

mod hub;
mod policy;
mod server;
pub mod setup;
mod tools;
mod view;

pub use hub::{Card, CardKind, Hub};
pub use policy::{Access, DEFAULT_PORT, Policy, new_token};
pub use server::{Running, ServerError, start};

use trillo_core::client::Client;

/// Work for the thread that owns the [`Client`].
pub type Job = Box<dyn FnOnce(&mut Client) + Send>;

/// What the app around the server provides.
pub trait Host: Send + Sync + 'static {
    /// Runs `job` on the engine thread, after what it is doing now; false
    /// when the engine is gone (the app is closing). `writes`: the job may
    /// change chats (the window then shows them again). After every job the
    /// engine calls [`Hub::scan`].
    fn run(&self, job: Job, writes: bool) -> bool;
    /// The words inside a document someone sent (PDF, text…), when it has
    /// any that can be read.
    fn file_text(&self, name: &str, bytes: &[u8]) -> Option<String>;
    /// The proposals waiting for the user changed: redraw them.
    fn changed(&self);
}
