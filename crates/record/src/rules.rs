//! What to keep and what to give up first.

use std::collections::HashMap;

use config::{Config, Keeping, Storage};
use events::Known;
use index::Segment;

const DAY_MS: f64 = 86_400_000.0;
/// The analysis has to have judged a recording before it can be given up.
const YOUNGEST_MS: i64 = 600_000;
/// Between two pictures, or while the analysis starts again.
const GAP_MS: i64 = 15_000;

/// Settings of the whole program and of each camera.
pub struct Rules {
    pub storage: Storage,
    cameras: HashMap<String, Rule>,
    other: Rule,
}

#[derive(Debug, Clone, Copy)]
pub struct Rule {
    keep: Keeping,
    /// Something looks at this camera, so a time without motion means something.
    analysed: bool,
    before_ms: i64,
    after_ms: i64,
}

impl Rules {
    pub fn new(config: &Config) -> Self {
        let storage = &config.storage;
        let rule = |keep, analysed| Rule {
            keep,
            analysed,
            before_ms: (storage.before_event_s * 1000.0) as i64,
            after_ms: (storage.after_event_s * 1000.0) as i64,
        };
        let cameras = config.cameras.iter().map(|c| {
            let keep = storage.keeping(Some(c));
            (c.name.clone(), rule(keep, c.detect.is_some()))
        });
        // What is recorded counts, should a name occur twice.
        let others = config
            .others
            .iter()
            .map(|o| (o.name.clone(), rule(storage.keeping_by(o.keep), o.detects)));
        Self {
            cameras: others.chain(cameras).collect(),
            // Of cameras that nobody knows any more.
            other: rule(storage.keeping(None), true),
            storage: storage.clone(),
        }
    }

    pub fn of(&self, camera: &str) -> &Rule {
        self.cameras.get(camera).unwrap_or(&self.other)
    }

    /// Whether some recordings are worth more than others.
    pub fn differ(&self) -> bool {
        let mut all = self.cameras.values().chain([&self.other]);
        all.any(|r| r.keep.motion.is_some() || r.keep.events.is_some())
    }
}

/// Whether the times cover all of it, apart from short gaps.
fn covered(times: &[(i64, i64)], from: i64, to: i64) -> bool {
    let mut reached = from - GAP_MS;
    for (start, end) in times {
        if *start > reached + GAP_MS {
            break;
        }
        reached = reached.max(*end);
    }
    reached + GAP_MS >= to
}

impl Rule {
    /// Ages in milliseconds at which recordings have to be judged. The oldest
    /// comes last: nothing gets older than that. Empty if age does not matter.
    pub fn limits(&self) -> Vec<i64> {
        let Some(all) = self.keep.all else {
            return Vec::new();
        };
        let ms = |days: f64| ((days * DAY_MS) as i64).max(YOUNGEST_MS);
        let longer = [self.keep.motion, self.keep.events].into_iter().flatten();
        let longer = longer.map(ms).filter(|l| *l > ms(all));
        let mut limits: Vec<_> = longer.chain([ms(all)]).collect();
        limits.sort_unstable();
        limits.dedup();
        limits
    }

    /// The time around a recording in which something matters for it.
    pub fn around(&self, s: &Segment) -> (i64, i64) {
        (s.start_ms - self.after_ms, s.end_ms() + self.before_ms)
    }

    /// Worth more than others of the same age. Without knowing what happened it
    /// may be anything.
    pub fn protects(&self, s: &Segment, known: Option<&Known>, now: i64) -> bool {
        let age = (now - s.end_ms()) as f64 / DAY_MS;
        let wanted = |days: Option<f64>| days.is_some_and(|d| age < d);
        let (motion, events) = (wanted(self.keep.motion), wanted(self.keep.events));
        if !motion && !events {
            return false;
        }
        let Some(known) = known else { return true };
        let (from, to) = self.around(s);
        let within = |times: &[(i64, i64)]| times.iter().any(|(a, b)| *a < to && *b >= from);
        motion && within(&known.motion)
            || events && within(&known.events)
            // Nobody knows what is in it, so it may be anything.
            || self.analysed && !covered(&known.watched, s.start_ms, s.end_ms())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = DAY_MS as i64;

    fn rules(storage: &str, camera: &str) -> Rules {
        let text = format!(
            "[storage]\nrecordings='/r'\ndata='/d'\n{storage}\n\
             [[camera]]\nname='a'\nmain='rtsp://h/'\nsub='rtsp://h/2'\n{camera}"
        );
        Rules::new(&Config::parse(&text, |_| None).unwrap())
    }
    fn segment(start_ms: i64) -> Segment {
        Segment {
            start_ms,
            duration_ms: 10_000,
            ..Segment::default()
        }
    }

    #[test]
    fn recordings_are_judged_at_each_limit() {
        let limits = |s: &str, c: &str| -> Vec<i64> {
            let limits = rules(s, c).of("a").limits();
            limits.iter().map(|l| l / DAY).collect()
        };
        assert!(limits("", "").is_empty());
        assert!(limits("keep_events_days=30", "").is_empty());
        assert_eq!(limits("keep_days=7", ""), [7]);
        assert_eq!(
            limits("keep_days=7\nkeep_events_days=30\nkeep_motion_days=14", ""),
            [7, 14, 30]
        );
        // Shorter than everything means nothing.
        assert_eq!(limits("keep_days=7\nkeep_events_days=3", ""), [7]);
        assert!(limits("keep_days=7", "keep_days='auto'").is_empty());
        let none = rules("keep_days=0\nkeep_events_days=3", "");
        assert_eq!(none.of("a").limits(), [YOUNGEST_MS, 3 * DAY]);
    }

    #[test]
    fn a_camera_that_is_off_keeps_its_rules() {
        let rules = rules("keep_days=7", "enabled=false\nkeep_days=90");
        assert_eq!(rules.of("a").limits(), [90 * DAY]);
        assert_eq!(rules.of("unknown").limits(), [7 * DAY]);
    }

    #[test]
    fn motion_and_events_protect_for_a_time() {
        let rules = rules("keep_events_days=30\nkeep_motion_days=2", "");
        assert!(rules.differ());
        let rule = rules.of("a");
        let known = Known {
            watched: vec![(0, 50_000), (60_000, DAY)],
            motion: vec![(100_000, 101_000)],
            events: vec![(200_000, 215_000)],
        };
        let protects =
            |start, days| rule.protects(&segment(start), Some(&known), start + days * DAY);
        assert!(!protects(50_000, 1), "nothing but a short gap");
        assert!(protects(95_000, 1) && !protects(95_000, 3), "motion");
        assert!(protects(205_000, 3) && !protects(205_000, 31), "an event");
        // Some seconds before and after belong to it.
        assert!(protects(186_000, 3) && protects(219_000, 3));
        assert!(!protects(180_000, 3) && !protects(221_000, 3));
        // The analysis did not run.
        assert!(protects(DAY + 60_000, 3));
    }

    #[test]
    fn without_detection_only_events_count() {
        let rules = rules("keep_events_days=30", "[camera.detect]\nenabled=false");
        let rule = rules.of("a");
        assert!(!rule.protects(&segment(0), Some(&Known::default()), DAY));
        assert!(rule.protects(&segment(0), None, DAY), "nobody can tell");
        assert!(!rule.protects(&segment(0), None, 31 * DAY));
        let known = Known {
            events: vec![(0, 5000)],
            ..Known::default()
        };
        assert!(rule.protects(&segment(0), Some(&known), DAY));
    }
}
