//! The "trillo" nudge: a short shake of a colleague's window plus a sound.
//!
//! Nudges are rate limited on the sender side so that nobody can spam a
//! colleague, and the receiver's presence decides whether they ring.

use crate::time::{Duration, Instant};

use trillo_protocol::Presence;

/// Minimum time between two trilli sent to the same person.
pub const MIN_INTERVAL: Duration = Duration::from_secs(20);

/// Remembers when the last trillo was sent to one person.
#[derive(Debug, Default, Clone)]
pub struct TrilloLimiter {
    last_sent: Option<Instant>,
}

impl TrilloLimiter {
    /// Returns `true` and records the send if a trillo may go out at `now`.
    pub fn try_send(&mut self, now: Instant) -> bool {
        match self.last_sent {
            Some(last) if now.saturating_duration_since(last) < MIN_INTERVAL => false,
            _ => {
                self.last_sent = Some(now);
                true
            }
        }
    }

    /// Time left before the next trillo is allowed.
    pub fn wait_left(&self, now: Instant) -> Duration {
        self.last_sent
            .map(|last| MIN_INTERVAL.saturating_sub(now.saturating_duration_since(last)))
            .unwrap_or_default()
    }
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
    fn second_trillo_inside_interval_is_blocked() {
        let t0 = Instant::now();
        let mut limiter = TrilloLimiter::default();
        assert!(limiter.try_send(t0));
        assert!(!limiter.try_send(t0 + Duration::from_secs(5)));
        assert_eq!(
            limiter.wait_left(t0 + Duration::from_secs(5)),
            Duration::from_secs(15)
        );
        assert!(limiter.try_send(t0 + MIN_INTERVAL));
    }

    #[test]
    fn do_not_disturb_receives_silently() {
        assert_eq!(delivery_for(Presence::DoNotDisturb), TrilloDelivery::Silent);
        assert_eq!(delivery_for(Presence::Away), TrilloDelivery::Ring);
    }
}
