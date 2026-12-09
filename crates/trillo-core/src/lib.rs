//! Trillo client logic without any user interface.
//!
//! Phase 3 moves chat state, sync and local storage here. For now it holds
//! the rules that the call prototype needs and that a future mobile app must
//! share with the desktop one.

pub mod trillo;

pub use trillo_protocol::Presence;
