//! What the analysis did during the measured period, from its own counters.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use events::{AnalyzerStatus, DetectStatus, Events, Histogram};
use serde::Serialize;

/// Limits of the project for the whole system on the reference machine.
const MAX_VRAM_MB: f64 = 3.5 * 1024.0;
const MIN_INFERENCES_PER_S: f64 = 80.0;
const MAX_STORED_S: f64 = 0.5;
const MAX_DROPPED_PERCENT: f64 = 1.0;

type Status = (AnalyzerStatus, BTreeMap<String, DetectStatus>);

/// Sums counters over restarts, after which they begin at zero.
#[derive(Default)]
pub struct Watch {
    last: Option<Status>,
    sum: Counts,
    /// Time of a kill that the analysis has not recovered from, and which start
    /// of the process was killed.
    killed: Option<(f64, i64)>,
    pub recovery_s: Vec<f64>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Counts {
    pub inferences: u64,
    pub batches: u64,
    pub inference_s: f64,
    pub stored: Vec<u64>,
    pub lost_changes: u64,
    pub received: u64,
    pub damaged: u64,
    pub selected: u64,
    pub quiet: u64,
    pub detected: u64,
    pub dropped_queue: u64,
    pub dropped_memory: u64,
    pub dropped_late: u64,
    pub dropped_error: u64,
    pub events: BTreeMap<String, u64>,
}

impl Counts {
    fn add(&mut self, now: &Status, before: &Status) {
        let ((a, cameras), (b, old)) = (now, before);
        self.inferences += a.inferences.saturating_sub(b.inferences);
        self.batches += a.batches.saturating_sub(b.batches);
        self.inference_s += (a.inference.sum_s - b.inference.sum_s).max(0.0);
        self.lost_changes += a.lost_changes.saturating_sub(b.lost_changes);
        self.stored.resize(a.stored.counts.len(), 0);
        for (i, sum) in self.stored.iter_mut().enumerate() {
            let count = |h: &Histogram| h.counts.get(i).copied().unwrap_or(0);
            *sum += count(&a.stored).saturating_sub(count(&b.stored));
        }
        let none = DetectStatus::default();
        for (name, c) in cameras {
            let o = old.get(name).unwrap_or(&none);
            for (sum, new, old) in [
                (&mut self.received, c.received, o.received),
                (&mut self.damaged, c.damaged, o.damaged),
                (&mut self.selected, c.selected, o.selected),
                (&mut self.quiet, c.quiet, o.quiet),
                (&mut self.detected, c.detected, o.detected),
                (&mut self.dropped_queue, c.dropped_queue, o.dropped_queue),
                (&mut self.dropped_memory, c.dropped_memory, o.dropped_memory),
                (&mut self.dropped_late, c.dropped_late, o.dropped_late),
                (&mut self.dropped_error, c.dropped_error, o.dropped_error),
            ] {
                *sum += new.saturating_sub(old);
            }
            *self.events.entry(name.clone()).or_default() += c.events.saturating_sub(o.events);
        }
    }

    /// Upper limit of the group of times the given share of frames fits in.
    fn stored_within(&self, share: f64) -> Option<f64> {
        let total: u64 = self.stored.iter().sum();
        let wanted = (total as f64 * share).ceil() as u64;
        let mut sum = 0;
        let place = self.stored.iter().position(|n| {
            sum += n;
            total > 0 && sum >= wanted
        })?;
        Some(
            Histogram::LIMITS
                .get(place)
                .copied()
                .unwrap_or(f64::INFINITY),
        )
    }

    /// Frames thrown away for lack of time or memory. What waited in the queue
    /// before decoding is counted in frames of the camera, the rest in chosen ones.
    fn dropped_percent(&self) -> f64 {
        let part = |n: u64, all: u64| n as f64 / all.max(1) as f64 * 100.0;
        part(self.dropped_queue, self.received)
            + part(
                self.dropped_memory + self.dropped_late + self.dropped_error,
                self.selected,
            )
    }
}

impl Watch {
    pub fn killed(&mut self, at: f64) {
        let started_ms = self.last.as_ref().map_or(0, |(a, _)| a.started_ms);
        self.killed = Some((at, started_ms));
    }

    /// Reads the state now. A database that cannot be read is tried again later.
    pub fn look(&mut self, database: &Path, now: f64) {
        if let Ok(status) = Events::open_read_only(database).and_then(|db| db.status()) {
            self.take(status, now);
        }
    }

    fn take(&mut self, status: Status, now: f64) {
        if let Some((at, started_ms)) = self.killed
            && status.0.started_ms != started_ms
            && status.0.inferences > 0
        {
            self.recovery_s.push(now - at);
            self.killed = None;
        }
        if let Some(last) = &self.last {
            let same = last.0.started_ms == status.0.started_ms;
            let nothing = Status::default();
            self.sum.add(&status, if same { last } else { &nothing });
        }
        self.last = Some(status);
    }

    pub fn report(
        self,
        capacity: bool,
        duration_s: f64,
        max_vram_mb: Option<f64>,
        stopped: bool,
    ) -> DetectionReport {
        let last = self.last.unwrap_or_default().0;
        DetectionReport {
            model: format!("{} on {}", last.model, last.card),
            capacity,
            duration_s,
            counts: self.sum,
            recovery_s: self.recovery_s,
            max_vram_mb,
            // Never coming back after a kill is the same as stopping.
            stopped: stopped || self.killed.is_some() || last.error.is_some(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DetectionReport {
    pub model: String,
    /// Measures how much the card can do, so frames are dropped on purpose.
    pub capacity: bool,
    pub duration_s: f64,
    pub counts: Counts,
    pub recovery_s: Vec<f64>,
    pub max_vram_mb: Option<f64>,
    /// The process stopped although it should have been running.
    pub stopped: bool,
}

impl DetectionReport {
    /// What is limited: name, result and whether it is within the limit.
    fn limits(&self) -> Vec<(&'static str, String, bool)> {
        let c = &self.counts;
        let mut list = vec![(
            "analysis did not stop",
            if self.stopped { "stopped" } else { "yes" }.into(),
            !self.stopped,
        )];
        if let Some(vram) = self.max_vram_mb {
            list.push((
                "graphics memory ≤ 3.5 GB",
                format!("{vram:.0} MB"),
                vram > 0.0 && vram <= MAX_VRAM_MB,
            ));
        }
        if self.capacity {
            let speed = c.inferences as f64 / self.duration_s;
            let what = "≥ 80 pictures/s through the model";
            list.push((what, format!("{speed:.1}"), speed >= MIN_INFERENCES_PER_S));
            return list;
        }
        let stored = c.stored_within(0.95);
        list.push((
            "95 % of detections stored within 0.5 s",
            stored.map_or("nothing stored".into(), |s| format!("within {s} s")),
            stored.is_some_and(|s| s <= MAX_STORED_S),
        ));
        let dropped = c.dropped_percent();
        list.push((
            "dropped frames < 1 %",
            format!("{dropped:.2} %"),
            c.selected > 0 && dropped < MAX_DROPPED_PERCENT,
        ));
        list.push((
            "no change of an event lost",
            c.lost_changes.to_string(),
            c.lost_changes == 0,
        ));
        list
    }

    pub fn passed(&self) -> bool {
        self.limits().iter().all(|(_, _, ok)| *ok)
    }

    pub fn markdown(&self) -> Result<String> {
        let c = &self.counts;
        let mut t = String::new();
        writeln!(t, "\n## Detection\n\n{}\n", self.model)?;
        if self.capacity {
            writeln!(
                t,
                "More pictures were asked for than the card can do, to find the limit.\n"
            )?;
        }
        writeln!(t, "| limit | result | |\n|---|---|---|")?;
        for (what, result, ok) in self.limits() {
            let word = if ok { "ok" } else { "**FAIL**" };
            writeln!(t, "| {what} | {result} | {word} |")?;
        }
        let per_s = |n: u64| n as f64 / self.duration_s;
        writeln!(t, "\n| measured | |\n|---|---|")?;
        for (what, value) in [
            ("frames received per s", per_s(c.received)),
            ("frames chosen per s", per_s(c.selected)),
            ("of them without motion per s", per_s(c.quiet)),
            ("pictures through the model per s", per_s(c.inferences)),
            (
                "one run of the model, mean ms",
                c.inference_s / c.batches.max(1) as f64 * 1000.0,
            ),
            (
                "pictures per run, mean",
                c.inferences as f64 / c.batches.max(1) as f64,
            ),
        ] {
            writeln!(t, "| {what} | {value:.1} |")?;
        }
        let half = c.stored_within(0.5).unwrap_or_default();
        writeln!(t, "| half of the detections stored within | {half} s |")?;
        for (what, value) in [
            ("damaged frames", c.damaged),
            ("dropped before decoding", c.dropped_queue),
            ("dropped without free memory", c.dropped_memory),
            ("dropped for a newer picture", c.dropped_late),
            ("lost by an error", c.dropped_error),
            ("events", c.events.values().sum()),
        ] {
            writeln!(t, "| {what} | {value} |")?;
        }
        for s in &self.recovery_s {
            writeln!(t, "| detecting again after a kill | {s:.0} s |")?;
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(started_ms: i64, inferences: u64, late: u64) -> Status {
        let mut a = AnalyzerStatus {
            started_ms,
            inferences,
            batches: inferences,
            ..Default::default()
        };
        for _ in 0..inferences {
            a.stored.add(0.12);
        }
        let c = DetectStatus {
            received: 2 * inferences,
            selected: inferences + late,
            detected: inferences,
            dropped_late: late,
            events: inferences / 10,
            ..Default::default()
        };
        (a, [("cam01".to_owned(), c)].into())
    }

    #[test]
    fn counts_go_on_after_a_restart() {
        let mut w = Watch::default();
        w.take(status(1, 100, 5), 0.0);
        w.take(status(1, 150, 5), 10.0);
        w.killed(12.0);
        w.take(status(1, 150, 5), 13.0);
        w.take(status(2, 0, 0), 14.0);
        w.take(status(2, 30, 0), 16.0);
        w.take(status(2, 50, 0), 20.0);
        assert_eq!(w.recovery_s, [4.0]);
        let r = w.report(false, 20.0, Some(900.0), false);
        assert_eq!((r.counts.inferences, r.counts.dropped_late), (100, 0));
        assert_eq!(r.counts.events["cam01"], 10);
        assert_eq!(r.counts.stored_within(0.95), Some(0.15));
        assert!(r.passed(), "{:?}", r.limits());
        assert!(
            r.markdown()
                .unwrap()
                .contains("| detecting again after a kill | 4 s |")
        );
    }

    #[test]
    fn every_limit_can_fail() {
        let run = |last: Status, capacity, vram, stopped| {
            let mut w = Watch::default();
            w.take(status(1, 0, 0), 0.0);
            w.take(last, 10.0);
            w.report(capacity, 10.0, Some(vram), stopped).passed()
        };
        assert!(run(status(1, 1000, 0), false, 900.0, false));
        assert!(run(status(1, 1000, 500), true, 900.0, false));
        assert!(!run(status(1, 1000, 0), false, 900.0, true));
        assert!(!run(status(1, 1000, 0), false, 4000.0, false));
        assert!(!run(status(1, 1000, 0), false, 0.0, false), "not measured");
        assert!(!run(status(1, 1000, 20), false, 900.0, false));
        assert!(!run(status(1, 700, 0), true, 900.0, false));
        assert!(
            !run(status(1, 0, 0), false, 900.0, false),
            "nothing detected"
        );
        let mut slow = status(1, 1000, 0);
        (0..100).for_each(|_| slow.0.stored.add(0.6));
        assert!(!run(slow, false, 900.0, false));
    }

    #[test]
    fn an_analysis_that_never_came_back_has_stopped() {
        let mut w = Watch::default();
        w.take(status(1, 0, 0), 0.0);
        w.take(status(1, 1000, 0), 10.0);
        w.killed(11.0);
        w.take(status(1, 1000, 0), 12.0);
        assert!(!w.report(false, 12.0, Some(900.0), false).passed());
    }
}
