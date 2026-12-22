//! Writes `report.md`, `summary.json` and `anomalies.csv`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::detection::DetectionReport;
use crate::gaps::Analysis;
use crate::monitor::Series;

#[derive(Debug, Serialize)]
pub struct CameraReport {
    pub camera: String,
    pub segments: usize,
    pub unreadable_segments: u64,
    #[serde(flatten)]
    pub analysis: Analysis,
}

#[derive(Debug, Serialize)]
pub struct FaultReport {
    pub kind: String,
    pub camera: Option<String>,
    pub start: f64,
    pub end: f64,
    /// Seconds from the end of the fault to the first intact recorded frame.
    pub recovery_s: Option<f64>,
    /// After a kill: seconds of video before it that did not survive.
    pub lost_before_s: Option<f64>,
}

/// Most a killed recorder may lose of what it had received.
pub const MAX_LOST_S: f64 = 10.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stats {
    pub mean: f64,
    pub p95: f64,
    pub max: f64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub scenario: String,
    pub recorder: String,
    pub command: String,
    pub hardware: Vec<String>,
    pub start: f64,
    pub duration_s: u64,
    pub recorded_gb: f64,
    /// The recorder process stopped although it should have been running.
    pub recorder_stopped: bool,
    pub faults: Vec<FaultReport>,
    pub cameras: Vec<CameraReport>,
    pub detection: Option<DetectionReport>,
    pub resources: BTreeMap<String, Stats>,
}

pub fn summarize(series: &Series) -> BTreeMap<String, Stats> {
    let mut result = BTreeMap::new();
    for ((source, metric), values) in series {
        let mut sorted = values.clone();
        sorted.sort_by(f64::total_cmp);
        let Some(&max) = sorted.last() else { continue };
        let rank = (sorted.len() as f64 * 0.95).ceil() as usize;
        let stats = Stats {
            mean: sorted.iter().sum::<f64>() / sorted.len() as f64,
            p95: sorted[rank.saturating_sub(1)],
            max,
        };
        result.insert(format!("{source} {metric}"), stats);
    }
    result
}

impl Report {
    pub fn unplanned(&self) -> usize {
        self.cameras
            .iter()
            .map(|c| c.analysis.unplanned().count())
            .sum()
    }

    pub fn passed(&self) -> bool {
        let unreadable: u64 = self.cameras.iter().map(|c| c.unreadable_segments).sum();
        let lost = self.faults.iter().filter_map(|f| f.lost_before_s);
        self.unplanned() == 0
            && unreadable == 0
            && !self.recorder_stopped
            && lost.fold(0.0, f64::max) <= MAX_LOST_S
            && self.detection.as_ref().is_none_or(DetectionReport::passed)
    }

    pub fn write(&self, dir: &Path) -> Result<()> {
        fs::write(
            dir.join("summary.json"),
            serde_json::to_string_pretty(self)?,
        )?;
        let mut csv = String::from("camera,kind,start_s,end_s,frames,fault\n");
        for c in &self.cameras {
            for a in &c.analysis.anomalies {
                let kind = serde_json::to_string(&a.kind)?;
                let fault = a.fault.as_deref().unwrap_or("");
                let (from, to) = (a.start - self.start, a.end - self.start);
                let kind = kind.trim_matches('"');
                writeln!(
                    csv,
                    "{},{kind},{from:.2},{to:.2},{},{fault}",
                    c.camera, a.frames
                )?;
            }
        }
        fs::write(dir.join("anomalies.csv"), csv)?;
        fs::write(dir.join("report.md"), self.markdown()?)?;
        Ok(())
    }

    pub fn markdown(&self) -> Result<String> {
        let mut t = String::new();
        writeln!(t, "# Test report: {}\n", self.scenario)?;
        let result = if self.passed() { "PASS" } else { "FAIL" };
        writeln!(
            t,
            "**Result: {result}**, {} problems not explained by a fault\n",
            self.unplanned()
        )?;
        writeln!(t, "- Recorder: {}", self.recorder)?;
        writeln!(t, "- Command: `{}`", self.command)?;
        writeln!(
            t,
            "- Measured period: {} s, {} cameras",
            self.duration_s,
            self.cameras.len()
        )?;
        writeln!(t, "- Recorded data: {:.1} GB", self.recorded_gb)?;
        for line in &self.hardware {
            writeln!(t, "- {line}")?;
        }
        if self.recorder_stopped {
            writeln!(t, "- **The recorder stopped during the test**")?;
        }
        writeln!(t, "\n## Recording\n")?;
        writeln!(
            t,
            "Undecodable frames are intact but depend on a lost or damaged one; a player"
        )?;
        writeln!(
            t,
            "shows them grey or smeared. A camera that restarts also starts its video from the"
        )?;
        writeln!(
            t,
            "beginning, so frames missing after an outage or restart are not an exact count.\n"
        )?;
        writeln!(
            t,
            "| camera | frames | missing | damaged | undecodable | not explained |"
        )?;
        writeln!(t, "|---|---|---|---|---|---|")?;
        for c in &self.cameras {
            let a = &c.analysis;
            writeln!(
                t,
                "| {} | {} | {} | {} | {} | {} |",
                c.camera,
                a.recorded_frames,
                a.missing_frames,
                a.damaged_frames,
                a.undecodable_frames,
                a.unplanned().count()
            )?;
        }
        if !self.faults.is_empty() {
            writeln!(
                t,
                "\n## Faults\n\n| at | kind | camera | duration | recording back after |"
            )?;
            writeln!(t, "|---|---|---|---|---|")?;
            for f in &self.faults {
                writeln!(
                    t,
                    "| {:.0} s | {} | {} | {:.0} s | {} |",
                    f.start - self.start,
                    f.kind,
                    f.camera.as_deref().unwrap_or(match f.kind.as_str() {
                        "kill_analyzer" => "analyzer",
                        _ => "recorder",
                    }),
                    f.end - f.start,
                    match (f.recovery_s, f.lost_before_s) {
                        (Some(s), Some(lost)) => format!("{s:.1} s, lost {lost:.1} s before"),
                        (Some(s), None) => format!("{s:.1} s"),
                        _ if f.kind == "clock_step" => "not applicable".into(),
                        _ if f.kind == "kill_analyzer" => "not interrupted".into(),
                        _ => "not at all".into(),
                    }
                )?;
            }
        }
        if let Some(detection) = &self.detection {
            t += &detection.markdown()?;
        }
        writeln!(
            t,
            "\n## Resources\n\n| metric | mean | p95 | max |\n|---|---|---|---|"
        )?;
        for (name, s) in &self.resources {
            writeln!(
                t,
                "| {name} | {:.1} | {:.1} | {:.1} |",
                s.mean, s.p95, s.max
            )?;
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_series() {
        let mut series = Series::new();
        series.insert(
            ("gpu".into(), "x".into()),
            (1..=100).map(f64::from).collect(),
        );
        let s = &summarize(&series)["gpu x"];
        assert_eq!(
            *s,
            Stats {
                mean: 50.5,
                p95: 95.0,
                max: 100.0
            }
        );
    }

    #[test]
    fn unreadable_segment_or_stopped_recorder_fails_the_test() {
        let report = |unreadable_segments, recorder_stopped| Report {
            scenario: "t".into(),
            recorder: "r".into(),
            command: "c".into(),
            hardware: vec![],
            start: 0.0,
            duration_s: 1,
            recorded_gb: 0.0,
            recorder_stopped,
            faults: vec![],
            cameras: vec![CameraReport {
                camera: "cam01".into(),
                segments: 1,
                unreadable_segments,
                analysis: Analysis::default(),
            }],
            detection: None,
            resources: BTreeMap::new(),
        };
        assert!(report(0, false).passed());
        assert!(!report(1, false).passed());
        assert!(!report(0, true).passed());
    }
}
