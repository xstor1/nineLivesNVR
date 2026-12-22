//! Compares recorded frames with what the camera sent.

use std::collections::HashMap;

use serde::Serialize;

use crate::frames::SourceClip;

/// Two neighbouring frames further apart than this are a gap in time. Segment
/// start times have a resolution of one second, so it cannot be much smaller.
pub const TIME_GAP_S: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordedFrame {
    /// Wall clock time as recorded, in seconds since the epoch.
    pub time: f64,
    pub hash: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Frames the camera sent are not in the recording.
    Missing,
    /// Frames are recorded but differ from what the camera sent.
    Damaged,
    /// Nothing recorded for a while.
    TimeGap,
    /// Recorded time goes backwards.
    TimeReversed,
}

/// Period in which a camera is expected to misbehave.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub start: f64,
    pub end: f64,
    pub label: String,
    /// Whether recorded time may go back. Video that only arrives late must
    /// still get the time it was taken.
    pub reverses_time: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Anomaly {
    pub kind: Kind,
    pub start: f64,
    pub end: f64,
    pub frames: u64,
    /// Fault that explains it; `None` means the recorder is to blame.
    pub fault: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Analysis {
    pub recorded_frames: u64,
    pub missing_frames: u64,
    pub damaged_frames: u64,
    /// Intact frames that refer to a missing or damaged one, so a decoder shows
    /// grey or smeared picture until the next keyframe.
    pub undecodable_frames: u64,
    pub anomalies: Vec<Anomaly>,
}

impl Analysis {
    pub fn unplanned(&self) -> impl Iterator<Item = &Anomaly> {
        self.anomalies.iter().filter(|a| a.fault.is_none())
    }
}

/// `frames` must be in the order they were written. `period` is the time that
/// has to be covered. Problems further than `slack_s` outside it are ignored;
/// tests that move the clock need slack to keep the shifted part in view.
pub fn analyze(
    clips: &[SourceClip],
    frames: &[RecordedFrame],
    period: (f64, f64),
    slack_s: f64,
    windows: &[Window],
) -> Analysis {
    let mut index: HashMap<u128, Vec<(usize, usize)>> = HashMap::new();
    for (c, clip) in clips.iter().enumerate() {
        for (i, hash) in clip.hashes.iter().enumerate() {
            index.entry(*hash).or_default().push((c, i));
        }
    }

    let mut result = Analysis::default();
    let mut add = |started: bool, kind, start: f64, end: f64, frames| {
        let (from, to) = (start.min(end), start.max(end));
        if !started || to < period.0 - slack_s || from > period.1 + slack_s {
            return;
        }
        let fault = windows
            .iter()
            .filter(|w| kind != Kind::TimeReversed || w.reverses_time)
            .find(|w| from <= w.end && to >= w.start)
            .map(|w| w.label.clone());
        result.anomalies.push(Anomaly {
            kind,
            start,
            end,
            frames,
            fault,
        });
    };

    // Position of the last recognised frame, and damaged frames seen since then.
    let mut last: Option<(usize, usize)> = None;
    let mut unknown_since_last = 0u64;
    let mut previous_time: Option<f64> = None;
    let mut reference_lost = false;
    let mut undecodable = 0u64;

    // Whatever happens before the measured period, such as joining a stream in
    // the middle of a frame, does not count.
    let mut started = false;

    for frame in frames {
        started |= frame.time >= period.0;
        let before = previous_time.unwrap_or(period.0);
        if frame.time - before > TIME_GAP_S {
            add(started, Kind::TimeGap, before, frame.time, 0);
        } else if previous_time.is_some() && before - frame.time > TIME_GAP_S {
            add(started, Kind::TimeReversed, before, frame.time, 0);
        }
        previous_time = Some(frame.time);

        let Some(candidates) = index.get(&frame.hash) else {
            add(started, Kind::Damaged, frame.time, frame.time, 1);
            unknown_since_last += 1;
            reference_lost = true;
            continue;
        };
        // Identical frames may occur more than once; take the nearest one ahead.
        let steps = |&(c, i): &(usize, usize)| match last {
            Some((lc, li)) if lc == c => {
                let len = clips[c].hashes.len();
                (i + len - li - 1) % len
            }
            _ => i,
        };
        let Some(&position) = candidates.iter().min_by_key(|p| steps(p)) else {
            continue;
        };
        if last.is_some() {
            let skipped = (steps(&position) as u64).saturating_sub(unknown_since_last);
            if skipped > 0 {
                add(started, Kind::Missing, before, frame.time, skipped);
                reference_lost = true;
            }
        }
        // Joining a stream in the middle leaves nothing to refer to either.
        if last.is_none_or(|(clip, _)| clip != position.0) {
            reference_lost = true;
        }
        if clips[position.0].keyframes[position.1] {
            reference_lost = false;
        } else if reference_lost && started && frame.time <= period.1 + slack_s {
            undecodable += 1;
        }
        last = Some(position);
        unknown_since_last = 0;
    }

    let end = previous_time.unwrap_or(period.0);
    if period.1 - end > TIME_GAP_S {
        add(true, Kind::TimeGap, end, period.1, 0);
    }

    let sum = |a: &[Anomaly], kind| a.iter().filter(|a| a.kind == kind).map(|a| a.frames).sum();
    result.recorded_frames = frames.len() as u64;
    result.missing_frames = sum(&result.anomalies, Kind::Missing);
    result.damaged_frames = sum(&result.anomalies, Kind::Damaged);
    result.undecodable_frames = undecodable;
    result
}

/// Seconds from `end` to the first intact frame recorded afterwards.
///
/// Looks behind the last frame older than `end` instead of at the first newer
/// one, because frames from a time when the clock was ahead look newer as well.
pub fn recovery(clips: &[SourceClip], frames: &[RecordedFrame], end: f64) -> Option<f64> {
    let after = frames
        .iter()
        .rposition(|f| f.time < end)
        .map_or(0, |i| i + 1);
    let intact = |f: &&RecordedFrame| clips.iter().any(|c| c.hashes.contains(&f.hash));
    frames[after..].iter().find(intact).map(|f| f.time - end)
}

/// Seconds between the last frame recorded before `start` and `start`.
pub fn lost_before(frames: &[RecordedFrame], start: f64) -> f64 {
    let times = frames.iter().map(|f| f.time).filter(|t| *t <= start);
    start - times.fold(f64::NEG_INFINITY, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten frames at 1 fps, keyframes at 0 and 5.
    fn clip(base: u128) -> SourceClip {
        SourceClip {
            hashes: (0..10).map(|i| base + i).collect(),
            keyframes: (0..10).map(|i| i % 5 == 0).collect(),
        }
    }

    fn frames(hashes: impl IntoIterator<Item = u128>) -> Vec<RecordedFrame> {
        hashes
            .into_iter()
            .enumerate()
            .map(|(i, hash)| RecordedFrame {
                time: 100.0 + i as f64,
                hash,
            })
            .collect()
    }

    fn window(start: f64, end: f64) -> Window {
        Window {
            start,
            end,
            label: "outage".into(),
            reverses_time: false,
        }
    }

    #[test]
    fn complete_recording_across_loops_is_clean() {
        let f = frames((5..35).map(|i| i % 10));
        let a = analyze(&[clip(0)], &f, (100.0, 129.0), 0.0, &[]);
        assert_eq!(a.anomalies, vec![]);
        assert_eq!((a.recorded_frames, a.undecodable_frames), (30, 0));
    }

    #[test]
    fn counts_missing_frames_and_their_consequences() {
        // 2 and 3 are missing, so 4 cannot be decoded; 5 is a keyframe.
        let f = frames([0, 1, 4, 5, 6]);
        let a = analyze(&[clip(0)], &f, (100.0, 104.0), 0.0, &[]);
        assert_eq!((a.missing_frames, a.undecodable_frames), (2, 1));
        assert_eq!(a.unplanned().count(), 1);
    }

    #[test]
    fn frames_before_the_first_keyframe_cannot_be_decoded() {
        let f = frames([2, 3, 4, 5, 6]);
        let a = analyze(&[clip(0)], &f, (100.0, 104.0), 0.0, &[]);
        assert_eq!((a.undecodable_frames, a.anomalies.len()), (3, 0));
        let later = analyze(&[clip(0)], &f, (102.0, 104.0), 0.0, &[]);
        assert_eq!(later.undecodable_frames, 1);
    }

    #[test]
    fn missing_frames_are_found_even_without_a_time_gap() {
        let f = frames([8, 9, 1, 2]);
        let a = analyze(&[clip(0)], &f, (100.0, 103.0), 0.0, &[]);
        assert_eq!(a.missing_frames, 1);
    }

    #[test]
    fn damaged_frame_is_not_counted_as_missing_too() {
        let f = frames([0, 1, 999, 3, 4, 5]);
        let a = analyze(&[clip(0)], &f, (100.0, 105.0), 0.0, &[]);
        assert_eq!(
            (a.damaged_frames, a.missing_frames, a.undecodable_frames),
            (1, 0, 2)
        );
    }

    #[test]
    fn anomaly_inside_fault_window_is_planned() {
        let mut f = frames([0, 1, 2]);
        f.push(RecordedFrame {
            time: 130.0,
            hash: 0,
        });
        let a = analyze(&[clip(0)], &f, (100.0, 130.0), 0.0, &[window(103.0, 128.0)]);
        assert!(a.anomalies.iter().any(|x| x.kind == Kind::TimeGap));
        assert_eq!(a.unplanned().count(), 0);
        let b = analyze(&[clip(0)], &f, (100.0, 130.0), 0.0, &[window(140.0, 150.0)]);
        assert!(b.unplanned().count() > 0);
    }

    #[test]
    fn empty_late_or_short_recording_is_a_gap() {
        let empty = analyze(&[clip(0)], &[], (100.0, 200.0), 0.0, &[]);
        assert_eq!(empty.unplanned().count(), 1);
        let f = frames([0, 1, 2]);
        let short = analyze(&[clip(0)], &f, (90.0, 200.0), 0.0, &[]);
        assert_eq!(
            short
                .unplanned()
                .filter(|a| a.kind == Kind::TimeGap)
                .count(),
            2
        );
    }

    #[test]
    fn problems_outside_the_measured_period_are_ignored() {
        let f = frames([0, 5, 6, 7, 8, 9]);
        let a = analyze(&[clip(0)], &f, (102.0, 105.0), 0.0, &[]);
        assert_eq!(a.anomalies, vec![]);
    }

    #[test]
    fn loss_while_the_clock_is_shifted_is_not_overlooked() {
        let mut f = frames([0, 1, 2, 5, 6, 7]);
        f[2..5].iter_mut().for_each(|x| x.time += 3600.0);
        // The clock is moved at 101.5 and set back before the frame at 105.
        let mut step = [window(101.0, 105.0)];
        step[0].reverses_time = true;
        let a = analyze(&[clip(0)], &f, (100.0, 105.0), 3600.0, &step);
        let lost: Vec<_> = a.unplanned().collect();
        assert_eq!(
            (lost.len(), lost[0].kind, lost[0].frames),
            (1, Kind::Missing, 2)
        );
    }

    #[test]
    fn slack_does_not_include_the_warm_up() {
        let f = frames([999, 1, 2, 3]);
        let a = analyze(&[clip(0)], &f, (101.0, 103.0), 3600.0, &[]);
        assert_eq!((a.anomalies.len(), a.damaged_frames), (0, 0));
    }

    #[test]
    fn loss_before_a_kill_is_measured_to_the_last_frame() {
        let f = frames([0, 1, 2]);
        assert_eq!(lost_before(&f, 104.5), 2.5);
        assert_eq!(lost_before(&[], 104.5), f64::INFINITY);
    }

    #[test]
    fn recovery_ignores_damaged_frames_and_an_earlier_clock_shift() {
        let mut f = frames([0, 1, 2, 3, 999, 5]);
        f[1].time += 3600.0;
        assert_eq!(recovery(&[clip(0)], &f, 103.5), Some(1.5));
        assert_eq!(recovery(&[clip(0)], &f, 200.0), None);
    }

    #[test]
    fn switching_to_the_other_clip_starts_at_its_beginning() {
        let f = frames([0, 1, 100, 101, 102]);
        let a = analyze(&[clip(0), clip(100)], &f, (100.0, 104.0), 0.0, &[]);
        assert_eq!(a.missing_frames, 0);
    }

    #[test]
    fn repeated_identical_frames_use_the_nearest_match() {
        let mut c = clip(0);
        c.hashes[7] = 2;
        let a = analyze(
            &[c.clone()],
            &frames([5, 6, 2, 8, 9]),
            (100.0, 104.0),
            0.0,
            &[],
        );
        assert_eq!(a.missing_frames, 0);
    }

    #[test]
    fn clock_going_back_is_reported() {
        let mut f = frames([0, 1, 2, 3]);
        f[2].time = 50.0;
        f[3].time = 51.0;
        let a = analyze(&[clip(0)], &f, (40.0, 101.0), 0.0, &[]);
        assert!(a.anomalies.iter().any(|x| x.kind == Kind::TimeReversed));
    }

    #[test]
    fn a_fault_of_the_camera_does_not_excuse_time_going_back() {
        let mut f = frames([0, 1, 2, 3]);
        f[1].time = 121.0;
        let a = analyze(&[clip(0)], &f, (100.0, 103.0), 30.0, &[window(90.0, 130.0)]);
        let left: Vec<_> = a.unplanned().map(|a| a.kind).collect();
        assert_eq!(left, [Kind::TimeReversed]);
    }
}
