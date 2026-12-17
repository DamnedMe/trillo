//! Trillo client logic without any user interface.
//!
//! - [`client::Client`]: the chat engine of one device (account, MLS groups,
//!   local archive, sync with the server).
//! - [`content`]: what a decrypted message contains.
//! - [`store`]: the local archive.
//! - [`api`]: the server's HTTP API; `live`: its WebSocket notifications.
//! - [`calendar`]: events and meetings, kept in the local archive.
//! - `chat_backup`: the monthly copy of the chats, sealed with a password.
//! - [`files`]: shared files besides the server: squeezing, the copy each
//!   computer keeps, the monthly backup.
//! - [`history`]: the copy of the archive handed to a newly linked device.
//! - [`links`]: links in a text and what a page says about itself.
//! - [`trillo`]: the nudge rules.
//! - [`time`]: clocks that also work in a browser.
//!
//! The crate builds for computers and for `wasm32-unknown-unknown`: the
//! phone web app runs this same engine in a browser worker. There the
//! `live` module is left out, because the page owns the WebSocket.

pub mod api;
pub mod calendar;
#[cfg(not(target_arch = "wasm32"))]
pub mod chat_backup;
pub mod client;
pub mod content;
pub mod files;
pub mod history;
mod http;
pub use trillo_protocol::links;
#[cfg(not(target_arch = "wasm32"))]
pub mod live;
pub mod store;
pub mod time;
pub mod trillo;

pub use trillo_protocol::Presence;
