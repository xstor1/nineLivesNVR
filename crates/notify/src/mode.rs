//! Whether people are at home, and whether they want to be left alone.

use config::{Notify, When};
use serde::{Deserialize, Serialize};

/// Nobody forgets for longer than this that messages are paused.
pub const LONGEST_PAUSE_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mode {
    pub away: bool,
    /// When that was switched.
    pub since_ms: i64,
    /// Until then no events are told, but failures are.
    pub quiet_until_ms: i64,
}

impl Mode {
    pub fn name(&self) -> &'static str {
        if self.away { "away" } else { "home" }
    }

    /// Whether a message about an event that began then is wanted now.
    pub fn lets(&self, rule: &Notify, start_ms: i64, now_ms: i64) -> bool {
        let fits = match rule.when {
            When::Always => true,
            When::Home => !self.away,
            // Who switches it and leaves is still seen by the cameras.
            When::Away => self.away && start_ms >= self.since_ms,
        };
        fits && !self.is_quiet(now_ms)
    }

    pub fn is_quiet(&self, now_ms: i64) -> bool {
        // A clock that was put right must not make a day longer.
        (0..=LONGEST_PAUSE_MS).contains(&(self.quiet_until_ms - 1 - now_ms))
    }
}
