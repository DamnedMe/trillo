//! Clocks that also work in a browser.
//!
//! `std::time::Instant::now()` and `SystemTime::now()` panic on
//! `wasm32-unknown-unknown`, so there these names come from `web-time`,
//! which asks the browser. Use them instead of `std::time` in this crate
//! and in code that hands an [`Instant`] to it.

pub use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::{Instant, SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
pub use web_time::{Instant, SystemTime, UNIX_EPOCH};

/// Milliseconds since 1970, as the protocol counts time.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
