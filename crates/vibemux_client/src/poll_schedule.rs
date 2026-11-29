#![forbid(unsafe_code)]
//! Adaptive polling schedule shared across frontend and bridge daemon readers.
//!
//! Keeps polling responsive while tasks or sessions are actively running,
//! relaxes to the base interval when connected and idle, and applies bounded
//! exponential backoff while the daemon is unavailable so idle offline
//! surfaces do not churn CPU or filesystem checks. Any explicit user action
//! resets backoff immediately.

use std::time::Duration;

const MAX_BACKOFF_SHIFT: u32 = 6;

/// Pure, deterministic polling schedule driven by observed daemon state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PollSchedule {
    active_interval: Duration,
    idle_interval: Duration,
    max_backoff: Duration,
    consecutive_failures: u32,
    active_work: bool,
}

impl PollSchedule {
    /// Creates a schedule with explicit active, idle, and max-backoff bounds.
    /// Zero durations are clamped to safe positive floors.
    #[must_use]
    pub fn new(active_interval: Duration, idle_interval: Duration, max_backoff: Duration) -> Self {
        let idle = if idle_interval.is_zero() {
            Duration::from_secs(5)
        } else {
            idle_interval
        };
        let active = if active_interval.is_zero() {
            idle
        } else {
            active_interval.min(idle)
        };
        let cap = max_backoff.max(idle);
        Self {
            active_interval: active,
            idle_interval: idle,
            max_backoff: cap,
            consecutive_failures: 0,
            active_work: false,
        }
    }

    /// Standard daemon reader schedule: 3 s while active work is running,
    /// 5 s while connected and idle, exponential backoff up to 30 s offline.
    #[must_use]
    pub fn standard() -> Self {
        Self::new(
            Duration::from_secs(3),
            Duration::from_secs(5),
            Duration::from_secs(30),
        )
    }

    /// Delay until the next automatic poll tick.
    #[must_use]
    pub fn next_delay(&self) -> Duration {
        if self.consecutive_failures == 0 {
            return if self.active_work {
                self.active_interval
            } else {
                self.idle_interval
            };
        }
        let shift = (self.consecutive_failures - 1).min(MAX_BACKOFF_SHIFT);
        let multiplier = 1u32 << shift;
        self.idle_interval
            .saturating_mul(multiplier)
            .min(self.max_backoff)
    }

    /// Records a healthy daemon poll and whether active work is in progress.
    pub fn record_connected(&mut self, active_work: bool) {
        self.consecutive_failures = 0;
        self.active_work = active_work;
    }

    /// Records an unreachable or failed daemon poll, advancing backoff.
    pub fn record_failure(&mut self) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1).min(8);
        self.active_work = false;
    }

    /// Resets backoff immediately, e.g. after an explicit user refresh.
    pub fn reset(&mut self) {
        self.consecutive_failures = 0;
    }

    #[must_use]
    pub const fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_and_idle_intervals_follow_observed_work() {
        let mut schedule = PollSchedule::standard();
        assert_eq!(schedule.next_delay(), Duration::from_secs(5));
        schedule.record_connected(true);
        assert_eq!(schedule.next_delay(), Duration::from_secs(3));
        schedule.record_connected(false);
        assert_eq!(schedule.next_delay(), Duration::from_secs(5));
    }

    #[test]
    fn failures_back_off_exponentially_to_cap_and_reset_on_recovery() {
        let mut schedule = PollSchedule::standard();
        schedule.record_failure();
        assert_eq!(schedule.next_delay(), Duration::from_secs(5));
        schedule.record_failure();
        assert_eq!(schedule.next_delay(), Duration::from_secs(10));
        schedule.record_failure();
        assert_eq!(schedule.next_delay(), Duration::from_secs(20));
        schedule.record_failure();
        assert_eq!(schedule.next_delay(), Duration::from_secs(30));
        schedule.record_failure();
        assert_eq!(schedule.next_delay(), Duration::from_secs(30));

        schedule.record_connected(false);
        assert_eq!(schedule.consecutive_failures(), 0);
        assert_eq!(schedule.next_delay(), Duration::from_secs(5));
    }

    #[test]
    fn explicit_reset_clears_backoff_immediately() {
        let mut schedule = PollSchedule::standard();
        for _ in 0..5 {
            schedule.record_failure();
        }
        assert_eq!(schedule.next_delay(), Duration::from_secs(30));
        schedule.reset();
        assert_eq!(schedule.next_delay(), Duration::from_secs(5));
    }
}
