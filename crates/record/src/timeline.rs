//! Maps timestamps of a camera to media time and to wall clock time.
//!
//! Cameras count time with their own clock, which drifts and sometimes jumps.
//! Frames arrive with a varying delay. The wall clock of this machine may be
//! corrected at any time. Media time has to run smoothly nevertheless.

use index::TICKS_PER_S;

/// A larger difference between media time and the wall clock is a jump, not drift.
const JUMP_MS: i64 = 1000;
/// Correction of drift per segment. Small enough not to be visible.
const DRIFT_MS: i64 = 50;

pub fn to_ms(ticks: i64) -> i64 {
    ticks * 1000 / TICKS_PER_S
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    pub pts: i64,
    pub wall_ms: i64,
}

/// Time of one uninterrupted run of frames. Media time starts at zero.
#[derive(Debug)]
pub struct Timeline {
    first_pts: i64,
    last: Arrival,
    last_decode: i64,
    /// Wall clock time of media time zero.
    zero_ms: i64,
    /// Smallest delay of a frame since the last correction.
    lag_ms: Option<i64>,
}

impl Timeline {
    pub fn start(at: Arrival) -> Self {
        Self {
            first_pts: at.pts,
            last: at,
            last_decode: -1,
            zero_ms: at.wall_ms,
            lag_ms: None,
        }
    }

    /// Whether the camera's clock jumped before this frame.
    pub fn broken_by(&self, next: Arrival) -> bool {
        let media = to_ms(next.pts - self.last.pts);
        let wall = (next.wall_ms - self.last.wall_ms).max(0);
        // B-frames go back a little. Forward, frames may come in a burst after
        // a stall, but not from further ahead than any buffer reaches.
        media < -JUMP_MS || media > wall + 10 * JUMP_MS
    }

    /// Decode and display time of a frame. Decode times always increase.
    pub fn add(&mut self, at: Arrival) -> (i64, i64) {
        let display = at.pts - self.first_pts;
        let decode = display.max(self.last_decode + 1);
        self.last_decode = decode;
        self.last = at;
        let lag = at.wall_ms - self.wall_ms(display);
        self.lag_ms = Some(self.lag_ms.map_or(lag, |l| l.min(lag)));
        (decode, display)
    }

    pub fn wall_ms(&self, media: i64) -> i64 {
        self.zero_ms + to_ms(media)
    }

    /// Follows slow drift. Call it between segments. Returns `false` if the
    /// difference is a jump and a new timeline has to be started.
    pub fn correct(&mut self) -> bool {
        let lag = self.lag_ms.take().unwrap_or(0);
        if lag.abs() > JUMP_MS {
            return false;
        }
        self.zero_ms += lag.clamp(-DRIFT_MS, DRIFT_MS);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pts_ms: i64, wall_ms: i64) -> Arrival {
        Arrival {
            pts: pts_ms * 90,
            wall_ms,
        }
    }

    #[test]
    fn delays_do_not_move_recorded_time() {
        let mut t = Timeline::start(at(500, 10_000));
        assert_eq!(t.add(at(500, 10_000)), (0, 0));
        assert_eq!(t.add(at(600, 10_900)), (9000, 9000));
        assert_eq!(t.wall_ms(9000), 10_100);
    }

    #[test]
    fn drift_is_followed_and_jumps_are_reported() {
        let mut t = Timeline::start(at(0, 0));
        t.add(at(10_000, 10_030));
        assert!(t.correct());
        assert_eq!(t.wall_ms(0), 30);
        t.add(at(20_000, 20_430));
        assert!(t.correct());
        assert_eq!(t.wall_ms(0), 80, "correction is limited");
        t.add(at(30_000, 3_630_000));
        assert!(!t.correct(), "wall clock moved by an hour");
    }

    #[test]
    fn one_late_frame_is_not_a_jump() {
        let mut t = Timeline::start(at(0, 0));
        t.add(at(1000, 6000));
        t.add(at(2000, 2010));
        assert!(t.correct());
    }

    #[test]
    fn decode_time_increases_with_b_frames() {
        let mut t = Timeline::start(at(0, 0));
        let times: Vec<_> = [0, 300, 100, 200, 600]
            .map(|ms| t.add(at(ms, ms)))
            .into_iter()
            .collect();
        assert!(times.windows(2).all(|w| w[0].0 < w[1].0), "{times:?}");
        assert_eq!(times[2].1, 9000);
        assert!(!t.broken_by(at(400, 700)));
    }

    #[test]
    fn camera_clock_jumps_break_the_timeline() {
        let mut t = Timeline::start(at(0, 0));
        t.add(at(1000, 1000));
        assert!(t.broken_by(at(3_600_000, 1100)));
        assert!(t.broken_by(at(-5000, 1100)));
        assert!(!t.broken_by(at(9000, 9000)), "a pause is fine");
        assert!(!t.broken_by(at(6000, 1100)), "so is a burst");
    }
}
