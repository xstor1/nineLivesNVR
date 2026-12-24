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
    /// When the last one left, which can be some minutes before it was noticed.
    pub left_ms: i64,
    /// The last time that nobody was at home, from when until when.
    pub past_ms: Option<(i64, i64)>,
}

/// Whoever has only forgotten the keys was not at home in between.
const KEYS_MS: i64 = 600_000;

impl Mode {
    pub fn name(&self) -> &'static str {
        if self.away { "away" } else { "home" }
    }

    /// `left_ms` is when the last one left.
    #[must_use]
    pub fn turned(mut self, away: bool, left_ms: i64, now_ms: i64) -> Self {
        if away == self.away {
            return self;
        }
        if away {
            let soon = self.past_ms.filter(|(_, back)| now_ms - back < KEYS_MS);
            self.left_ms = soon.map_or(left_ms, |(left, _)| left);
            self.past_ms = None;
        } else {
            self.past_ms = (self.left_ms > 0).then_some((self.left_ms, now_ms));
        }
        (self.away, self.since_ms) = (away, now_ms);
        self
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_remembers_when_nobody_was_at_home() {
        const MINUTE: i64 = 60_000;
        let left = Mode::default().turned(true, 5 * MINUTE, 15 * MINUTE);
        assert_eq!((left.left_ms, left.since_ms), (5 * MINUTE, 15 * MINUTE));
        assert_eq!(left.turned(true, 0, 16 * MINUTE), left);
        let back = left.turned(false, 0, 60 * MINUTE);
        assert_eq!(back.past_ms, Some((5 * MINUTE, 60 * MINUTE)));
        // Only the keys were forgotten.
        let again = back.turned(true, 62 * MINUTE, 62 * MINUTE);
        assert_eq!((again.left_ms, again.past_ms), (5 * MINUTE, None));
        let later = back.turned(true, 90 * MINUTE, 90 * MINUTE);
        assert_eq!(later.left_ms, 90 * MINUTE);
    }
}
