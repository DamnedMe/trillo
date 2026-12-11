//! The "trillo" nudge: a short shake of a colleague's window plus a sound.
//!
//! Nudges are rate limited: one a minute per person in each chat. The app
//! keeps the button resting, the server refuses one sent too soon, and the
//! receiver does not ring for one that slipped through. The receiver's
//! presence decides whether they ring at all.

use trillo_protocol::Presence;

pub use trillo_protocol::TRILLO_INTERVAL_MS;

/// Milliseconds left before another trillo may go out, given when the last
/// one went (`last_ms`) and the time now, both since the epoch.
pub fn wait_left_ms(last_ms: Option<i64>, now_ms: i64) -> i64 {
    last_ms
        .map(|last| (last + TRILLO_INTERVAL_MS - now_ms).clamp(0, TRILLO_INTERVAL_MS))
        .unwrap_or(0)
}

/// Whether a trillo that arrived at `at` should ring, given when the same
/// person last rang in the same chat. The server already refuses a second
/// one inside the minute; this keeps a modified app from ringing anyway.
/// The two times come from the server, a little apart from the moment it
/// checked: a few seconds of slack keep honest trilli ringing.
pub fn rings_again(previous_ms: Option<i64>, at_ms: i64) -> bool {
    const SLACK_MS: i64 = 5_000;
    previous_ms.is_none_or(|p| at_ms - p >= TRILLO_INTERVAL_MS - SLACK_MS)
}

/// How a received trillo is shown to its recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrilloDelivery {
    /// Shake the window and play the sound.
    Ring,
    /// Mark the chat only, silently (do not disturb).
    Silent,
}

/// Decides how a trillo reaches someone with the given presence.
pub fn delivery_for(presence: Presence) -> TrilloDelivery {
    if presence.accepts_trillo() {
        TrilloDelivery::Ring
    } else {
        TrilloDelivery::Silent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_trillo_a_minute() {
        let t0 = 1_000_000;
        assert_eq!(wait_left_ms(None, t0), 0);
        assert_eq!(wait_left_ms(Some(t0), t0 + 5_000), 55_000);
        assert_eq!(wait_left_ms(Some(t0), t0 + TRILLO_INTERVAL_MS), 0);
        // A clock behind the server's never asks for more than a minute.
        assert_eq!(wait_left_ms(Some(t0 + 30_000), t0), TRILLO_INTERVAL_MS);
    }

    #[test]
    fn a_second_trillo_inside_the_minute_does_not_ring() {
        let t0 = 1_000_000;
        assert!(rings_again(None, t0));
        assert!(!rings_again(Some(t0), t0));
        assert!(!rings_again(Some(t0), t0 + 10_000));
        assert!(rings_again(Some(t0), t0 + TRILLO_INTERVAL_MS - 50));
        assert!(rings_again(Some(t0), t0 + TRILLO_INTERVAL_MS));
    }

    #[test]
    fn do_not_disturb_receives_silently() {
        assert_eq!(delivery_for(Presence::DoNotDisturb), TrilloDelivery::Silent);
        assert_eq!(delivery_for(Presence::Away), TrilloDelivery::Ring);
    }
}
