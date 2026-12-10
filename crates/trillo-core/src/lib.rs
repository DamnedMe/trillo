//! Trillo client logic without any user interface.
//!
//! - [`client::Client`]: the chat engine of one device (account, MLS groups,
//!   local archive, sync with the server).
//! - [`content`]: what a decrypted message contains.
//! - [`store`]: the local archive.
//! - [`api`]: the server's HTTP API; [`live`]: its WebSocket notifications.
//! - [`calendar`]: events and meetings, kept in the local archive.
//! - [`trillo`]: the nudge rules.
//!
//! A future mobile app reuses this crate as it is.

pub mod api;
pub mod calendar;
pub mod client;
pub mod content;
pub mod live;
pub mod store;
pub mod trillo;

pub use trillo_protocol::Presence;
