//! Maps timestamps of a camera to media time and to wall clock time.
//!
//! Cameras count time with their own clock, which drifts and sometimes jumps.
//! Frames arrive with a varying delay, even the first one: a camera that froze or
//! a congested network delivers old video later and faster. The wall clock of
//! this machine may be corrected at any time. Media time has to run smoothly
//! nevertheless.

use index::TICKS_PER_S;

/// A larger difference between media time and the wall clock is a jump, not drift.
pub const JUMP_MS: i64 = 1000;
/// Correction of drift per segment. Small enough not to be visible.
const DRIFT_MS: i64 = 50;
/// For this long a run may turn out to have begun with delayed frames.
const START_MS: i64 = 60_000;
/// A smaller delay of the first frame is left to the correction of drift.
const LATE_START_MS: i64 = 250;
/// Video behind the clock for this long is no longer a congested network.
const LATE_MS: i64 = 60_000;

pub fn to_ms(ticks: i64) -> i64 {
    ticks * 1000 / TICKS_PER_S
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    pub pts: i64,
    pub wall_ms: i64,
    /// Time of a clock that nobody sets, to tell a delay from a changed clock.
    pub mono_ms: i64,
}

/// Time of one uninterrupted run of frames. Media time starts at zero.
#[derive(Debug)]
pub struct Timeline {
    first_pts: i64,
    last: Arrival,
    last_decode: i64,
    /// Wall clock time of media time zero.
    zero_ms: i64,
    /// Difference between the wall clock and the clock that nobody sets.
    clock_ms: i64,
    /// Smallest delay of a frame since the last correction. Negative if frames
    /// come before their time, which means that the first ones were late.
    lag_ms: Option<i64>,
    /// When a run stops being new, by the clock that nobody sets.
    settled_ms: i64,
    late_since_ms: Option<i64>,
}

impl Timeline {
    pub fn start(at: Arrival) -> Self {
        Self {
            first_pts: at.pts,
            last: at,
            last_decode: -1,
            zero_ms: at.wall_ms,
            clock_ms: at.wall_ms - at.mono_ms,
            lag_ms: None,
            settled_ms: at.mono_ms + START_MS,
            late_since_ms: None,
        }
    }

    /// Whether the camera's clock jumped before this frame.
    pub fn broken_by(&self, next: Arrival) -> bool {
        let media = to_ms(next.pts - self.last.pts);
        let wall = next.mono_ms - self.last.mono_ms;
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
        let lag = at.mono_ms + self.clock_ms - self.wall_ms(display);
        self.lag_ms = Some(self.lag_ms.map_or(lag, |l| l.min(lag)));
        (decode, display)
    }

    /// Media time of a timestamp.
    pub fn media(&self, pts: i64) -> i64 {
        pts.saturating_sub(self.first_pts)
    }

    /// Decode time of the last frame.
    pub fn position(&self) -> i64 {
        self.last_decode
    }

    pub fn wall_ms(&self, media: i64) -> i64 {
        self.zero_ms + to_ms(media)
    }

    /// Whether recorded times of this run may still have to be moved.
    pub fn is_new(&self) -> bool {
        self.last.mono_ms < self.settled_ms
    }
    pub fn settle(&mut self) {
        self.settled_ms = self.last.mono_ms;
    }

    /// How much later than later frames the first ones arrived.
    pub fn late_start(&self) -> Option<i64> {
        let late = -self.lag_ms?;
        (self.is_new() && late > LATE_START_MS).then_some(late)
    }
    pub fn move_back(&mut self, ms: i64) {
        self.zero_ms -= ms;
        self.lag_ms = self.lag_ms.map(|lag| lag + ms);
    }

    /// Follows slow drift. Call it between segments. Returns `false` if one of
    /// the clocks jumped and a new timeline has to be started.
    pub fn correct(&mut self) -> bool {
        let moved = self.last.wall_ms - self.last.mono_ms - self.clock_ms;
        let lag = self.lag_ms.take().unwrap_or(0) + moved;
        if moved.abs() > JUMP_MS || lag < -JUMP_MS {
            return false;
        }
        self.clock_ms += moved;
        if lag > JUMP_MS {
            let since = *self.late_since_ms.get_or_insert(self.last.mono_ms);
            return self.last.mono_ms - since < LATE_MS;
        }
        self.late_since_ms = None;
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
            mono_ms: wall_ms,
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
        let mut moved = at(30_000, 30_000);
        moved.wall_ms += 3_600_000;
        t.add(moved);
        assert!(!t.correct(), "wall clock moved by an hour");
    }

    #[test]
    fn delays_are_waited_out_but_not_forever() {
        let mut t = Timeline::start(at(0, 0));
        t.add(at(10_000, 13_000));
        assert!(t.correct());
        assert_eq!(t.wall_ms(0), 0);
        t.add(at(20_000, 20_000));
        assert!(t.correct());
        t.add(at(30_000, 33_000));
        assert!(t.correct());
        t.add(at(80_000, 83_000));
        assert!(t.correct());
        t.add(at(90_000, 93_000));
        assert!(!t.correct());
    }

    #[test]
    fn a_late_start_shows_when_frames_catch_up() {
        let mut t = Timeline::start(at(0, 5000));
        t.add(at(4000, 5100));
        assert_eq!(t.late_start(), Some(3900));
        t.move_back(3900);
        assert_eq!((t.wall_ms(0), t.late_start()), (1100, None));
        t.add(at(70_000, 70_100));
        assert_eq!(t.late_start(), None, "the run is no longer new");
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
