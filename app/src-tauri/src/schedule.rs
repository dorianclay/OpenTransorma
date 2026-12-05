//! When the open Library's background services run: the lease heartbeat every
//! [`HEARTBEAT_INTERVAL`], publishing every [`PUBLISH_INTERVAL`] while there are
//! unpublished changes, and re-reading another device's lease while the user waits for
//! it (docs/spec/library-database.md, "When to publish" and "Lease").
//!
//! Pure: the caller passes the time in, so tests need no clock.

use std::time::{Duration, Instant};

use opentransorma_core::library::{HEARTBEAT_INTERVAL, PUBLISH_INTERVAL};

/// How often another device's lease is re-read while the user chose **Wait**.
pub const WAIT_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// What is due now.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub heartbeat: bool,
    pub publish: bool,
}

/// The timers of one open Library.
#[derive(Debug, Clone)]
pub struct Schedule {
    next_heartbeat: Instant,
    next_publish: Instant,
}

impl Schedule {
    /// Timers for a Library opened at `now`.
    pub fn new(now: Instant) -> Self {
        Self {
            next_heartbeat: now + HEARTBEAT_INTERVAL,
            next_publish: now + PUBLISH_INTERVAL,
        }
    }

    /// What is due at `now`, given whether the working copy has unpublished changes,
    /// and moves each due timer on by its interval. A publish tick with nothing to
    /// publish does nothing. If the app slept through several ticks, each runs once.
    pub fn due(&mut self, now: Instant, unpublished: bool) -> Due {
        let mut due = Due::default();
        if now >= self.next_heartbeat {
            due.heartbeat = true;
            self.next_heartbeat = now + HEARTBEAT_INTERVAL;
        }
        if now >= self.next_publish {
            due.publish = unpublished;
            self.next_publish = now + PUBLISH_INTERVAL;
        }
        due
    }

    /// The next time anything may be due.
    pub fn next_wake(&self) -> Instant {
        self.next_heartbeat.min(self.next_publish)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn nothing_is_due_right_after_opening() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        assert_eq!(s.due(t0 + MIN, true), Due::default());
        assert_eq!(s.next_wake(), t0 + HEARTBEAT_INTERVAL);
    }

    #[test]
    fn heartbeats_every_five_minutes() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        assert!(s.due(t0 + 5 * MIN, false).heartbeat);
        assert!(!s.due(t0 + 6 * MIN, false).heartbeat);
        assert!(s.due(t0 + 10 * MIN, false).heartbeat);
    }

    #[test]
    fn publishes_every_ten_minutes_only_with_unpublished_changes() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        assert!(!s.due(t0 + 5 * MIN, true).publish);
        assert_eq!(
            s.due(t0 + 10 * MIN, false),
            Due {
                heartbeat: true,
                publish: false
            }
        );
        assert!(!s.due(t0 + 15 * MIN, true).publish, "not due yet");
        assert!(s.due(t0 + 20 * MIN, true).publish);
    }

    #[test]
    fn after_a_long_sleep_each_service_runs_once() {
        let t0 = Instant::now();
        let mut s = Schedule::new(t0);
        let woke = t0 + 120 * MIN;
        assert_eq!(
            s.due(woke, true),
            Due {
                heartbeat: true,
                publish: true
            }
        );
        assert_eq!(s.due(woke, true), Due::default());
        assert_eq!(s.next_wake(), woke + HEARTBEAT_INTERVAL);
    }
}
