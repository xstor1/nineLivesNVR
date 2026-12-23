//! Puts sound to the pictures it belongs to.
//!
//! Cameras count the time of both with different clocks. Most of them report now
//! and then what belongs together. Until then, and for all others, sound belongs
//! to the pictures that arrive with it, however late both are. In between the
//! clock of the sound counts, which runs evenly.

use index::TICKS_PER_S;
use media::mp4::Sample;
use tokio::sync::OwnedSemaphorePermit;

/// Nobody notices less, and reports are not more exact.
const NEAR: i64 = TICKS_PER_S / 20;
/// The same for a guess by what arrives together.
const FAR: i64 = TICKS_PER_S / 8;
/// Further away than any delay: a clock was set, or a report is nonsense.
const JUMP: i64 = 5 * TICKS_PER_S;
/// Pieces come in groups, so only the most punctual of several tells something.
const FIRST_LOOK: u32 = 16;
const LOOK: u32 = 256;

/// A piece of sound as it was received.
pub struct Noise {
    pub pts: i64,
    /// In units of the clock.
    pub length: u32,
    /// How often the clock ticks in a second.
    pub rate: u32,
    /// Timestamp of a picture at the same moment, if the camera told.
    pub picture: Option<i64>,
    pub data: Vec<u8>,
    pub space: Option<OwnedSemaphorePermit>,
}

#[derive(Default)]
pub struct Track {
    zero: Option<Zero>,
    /// End of the last piece. Time never goes back.
    end: i64,
    /// Of the current fragment.
    pub start: i64,
    pub samples: Vec<Sample>,
}

/// Where the clock of the sound belongs in the time of the pictures.
struct Zero {
    pts: i64,
    at: i64,
    /// The camera told it.
    told: bool,
    /// How far behind the pictures the most punctual piece came lately.
    least: i64,
    seen: u32,
    enough: u32,
}

impl Zero {
    fn new(pts: i64, at: i64, told: bool) -> Self {
        Self {
            pts,
            at,
            told,
            least: i64::MAX,
            seen: 0,
            enough: FIRST_LOOK,
        }
    }
}

impl Track {
    /// `position` is the time of the last picture before this piece, `said` the
    /// time that the camera gives for it.
    pub fn add(&mut self, noise: Noise, position: i64, said: Option<i64>) {
        let ticks = |n: i64| {
            let ticks = i128::from(n) * i128::from(TICKS_PER_S) / i128::from(noise.rate.max(1));
            i64::try_from(ticks).unwrap_or(i64::MAX)
        };
        // It was sent when it was complete, as the picture was.
        let duration = ticks(noise.length.into());
        let position = position.saturating_sub(duration);
        let far = |a: i64, b: i64| a.saturating_sub(b).saturating_abs();
        let said = said.filter(|s| far(*s, position) < JUMP);
        let zero = self
            .zero
            .get_or_insert_with(|| Zero::new(noise.pts, said.unwrap_or(position), said.is_some()));
        let mut at = zero
            .at
            .saturating_add(ticks(noise.pts.saturating_sub(zero.pts)));
        if let Some(said) = said {
            if far(at, said) > NEAR {
                *zero = Zero::new(noise.pts, said, true);
                at = said;
            }
            zero.told = true;
        } else if far(at, position) >= JUMP {
            *zero = Zero::new(noise.pts, position, false);
            at = position;
        } else if !zero.told {
            zero.least = zero.least.min(position - at);
            zero.seen += 1;
            if zero.seen >= zero.enough {
                if zero.least.abs() > FAR {
                    zero.at += zero.least;
                    at += zero.least;
                }
                (zero.least, zero.seen, zero.enough) = (i64::MAX, 0, LOOK);
            }
        }
        if at < self.end {
            // It was moved back. What would be heard twice is left out.
            return;
        }
        if let Some(last) = self.samples.last_mut() {
            // Without a gap even if the length of a piece is no whole number.
            last.duration = u32::try_from(at - self.end)
                .ok()
                .and_then(|gap| last.duration.checked_add(gap))
                .unwrap_or(last.duration);
        } else {
            self.start = at;
        }
        let duration = u32::try_from(duration).unwrap_or(0);
        self.end = at + i64::from(duration);
        self.samples.push(Sample {
            duration,
            offset: 0,
            key: true,
            data: noise.data,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AAC with 1024 values in a piece.
    fn noise(i: i64, rate: u32) -> Noise {
        Noise {
            pts: 777 + i * 1024,
            length: 1024,
            rate,
            picture: None,
            data: vec![1; 10],
            space: None,
        }
    }

    #[test]
    fn sound_has_no_gaps_and_keeps_its_speed() {
        let mut track = Track::default();
        let rate = 44_100;
        let mut end = None;
        // Ten minutes; pictures come ten times a second.
        for i in 0..600 * i64::from(rate) / 1024 {
            let now = 9000 + i * 1024 * TICKS_PER_S / i64::from(rate);
            track.add(noise(i, rate), now / 9000 * 9000, None);
            if i % 43 != 42 {
                continue;
            }
            // A fragment is full. The next one begins at most a tick later.
            let samples = std::mem::take(&mut track.samples);
            assert_eq!(samples.len(), 43);
            assert!(end.is_none_or(|end| (0..=1).contains(&(track.start - end))));
            let length: i64 = samples.iter().map(|s| i64::from(s.duration)).sum();
            end = Some(track.start + length);
        }
    }

    #[test]
    fn sound_that_drifts_away_is_brought_back() {
        let mut track = Track::default();
        // The clock of the sound is slower by one part in a thousand.
        let mut worst = 0;
        for i in 0..20_000 {
            let now = i * 5760 * 1001 / 1000;
            track.add(noise(i, 16_000), now, None);
            worst = worst.max((now - track.end).abs());
            track.samples.truncate(1);
        }
        assert!(worst < 2 * FAR, "{worst}");
    }

    #[test]
    fn sound_in_groups_is_not_late() {
        // Ten pieces of 64 ms at once, when the last of them is complete.
        let mut track = Track::default();
        for i in 0..400 {
            let arrives = (i / 10 + 1) * 10 * 5760;
            track.add(noise(i, 16_000), arrives, None);
        }
        assert_eq!(track.end, 400 * 5760);
    }

    #[test]
    fn the_camera_knows_best() {
        let mut track = Track::default();
        for i in 0..100 {
            let said = (i >= 50).then_some(i * 5760 - 30_000);
            track.add(noise(i, 16_000), i * 5760, said);
        }
        assert_eq!(track.end, 100 * 5760 - 30_000);
        // One report was a little different, another one nonsense.
        track.add(noise(100, 16_000), 100 * 5760, Some(100 * 5760 - 32_000));
        track.add(noise(101, 16_000), 101 * 5760, Some(1 << 50));
        track.add(noise(102, 16_000), 102 * 5760, None);
        assert_eq!(track.end, 103 * 5760 - 30_000);
    }

    #[test]
    fn a_clock_that_jumps_neither_repeats_nor_loses_time() {
        let mut track = Track::default();
        track.add(noise(0, 16_000), 90_000, None);
        let later = Noise {
            pts: 1 << 40,
            ..noise(0, 16_000)
        };
        track.add(later, 96_000, None);
        assert_eq!(track.samples.len(), 2);
        assert_eq!(track.samples[0].duration, 6000);
        let back = Noise {
            pts: i64::MIN,
            ..noise(0, 16_000)
        };
        track.add(back, 97_000, None);
        assert_eq!(track.samples.len(), 2, "this time has sound already");
        assert_eq!(track.end, 96_000);
    }
}
