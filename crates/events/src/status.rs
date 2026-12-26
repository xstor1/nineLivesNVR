//! How the analysis is doing, for the web interface and for metrics.

use std::collections::BTreeMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{Events, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectState {
    #[default]
    Connecting,
    Running,
    Waiting,
}

/// Counters start at zero when `analyze` starts.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectStatus {
    pub state: DetectState,
    /// Why the camera is not analysed. Never contains its address or password.
    pub error: Option<String>,
    pub width: i64,
    pub height: i64,
    pub connections: u64,
    /// Frames received from the camera.
    pub received: u64,
    pub decoded: u64,
    pub damaged: u64,
    /// Frames chosen for analysis.
    pub selected: u64,
    /// Chosen frames that were looked at by the model.
    pub detected: u64,
    /// Chosen frames without motion, which need no model.
    pub quiet: u64,
    /// Received frames thrown away because decoding was too slow.
    pub dropped_queue: u64,
    /// Chosen frames thrown away because no memory for pictures was free.
    pub dropped_memory: u64,
    /// Chosen frames replaced by a newer one before the model got to them.
    pub dropped_late: u64,
    /// Frames lost because decoding or the model failed.
    pub dropped_error: u64,
    /// Changes of light that were not taken for motion.
    pub light_changes: u64,
    pub events: u64,
    /// Wall clock time of the last motion, 0 for never.
    pub motion_ms: i64,
    /// Since when the camera shows something else than usual: it is covered or turned.
    pub unusual_ms: Option<i64>,
}

/// Counts of measured times in the form Prometheus expects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Histogram {
    /// Per limit of [`Histogram::LIMITS`], and one more for everything above.
    pub counts: Vec<u64>,
    pub sum_s: f64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            counts: vec![0; Self::LIMITS.len() + 1],
            sum_s: 0.0,
        }
    }
}

impl Histogram {
    pub const LIMITS: [f64; 16] = [
        0.005, 0.01, 0.02, 0.03, 0.05, 0.075, 0.1, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 0.75, 1.0, 5.0,
    ];

    pub fn add(&mut self, seconds: f64) {
        let place = Self::LIMITS.partition_point(|limit| *limit < seconds);
        if let Some(count) = self.counts.get_mut(place) {
            *count += 1;
            self.sum_s += seconds;
        }
    }
    pub fn count(&self) -> u64 {
        self.counts.iter().sum()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalyzerStatus {
    pub started_ms: i64,
    pub heartbeat_ms: i64,
    /// Problem that concerns all cameras, such as a missing graphics card.
    pub error: Option<String>,
    pub card: String,
    pub usage: machine::Card,
    pub process: machine::Process,
    pub model: String,
    /// Pictures the model has looked at and how many runs that took.
    pub inferences: u64,
    pub batches: u64,
    /// Time of one run of the model.
    pub inference: Histogram,
    /// From receiving a frame to its detections being stored.
    pub stored: Histogram,
    /// Events that could not be stored and were lost.
    pub lost_changes: u64,
    pub search: SearchStatus,
    pub describe: DescribeStatus,
    pub recognise: RecogniseStatus,
}

/// Preparing events for searching.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchStatus {
    /// Questions can be answered.
    pub ready: bool,
    pub error: Option<String>,
    /// Pictures that wait for the model.
    pub waiting: u32,
    pub understood: u64,
    pub unreadable: u64,
    /// Thrown away because too many waited.
    pub dropped: u64,
    pub questions: u64,
    /// Time spent on pictures and on the figures of people.
    pub seconds: f64,
}

/// Descriptions by a language model.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DescribeStatus {
    /// A server with a language model is configured.
    pub wanted: bool,
    /// Why there are no descriptions at the moment.
    pub error: Option<String>,
    /// Events that wait for the model.
    pub waiting: u32,
    pub described: u64,
    /// Of these the ones where the model does not see the object.
    pub doubtful: u64,
    /// Events the model could not describe.
    pub failed: u64,
    /// Pictures thrown away because too many waited.
    pub dropped: u64,
    /// Time spent waiting for the model.
    pub seconds: f64,
}

/// Number plates and faces.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecogniseStatus {
    /// One of them is switched on.
    pub wanted: bool,
    pub error: Option<String>,
    /// Looks at events. Each is looked at twice.
    pub looked: u64,
    /// Looks after which there was a face or a plate.
    pub faces: u64,
    pub plates: u64,
    /// ... or a cat or a dog.
    pub pets: u64,
    pub seconds: f64,
    /// Events nobody has looked at yet, and those that had to wait for too long.
    pub waiting: u32,
    pub dropped: u64,
    /// Pictures of people on which no face can be seen, by number.
    pub faceless: Vec<i64>,
}

/// Row name of [`AnalyzerStatus`]; cannot be the name of a camera.
const ANALYZER: &str = "*";

impl Events {
    pub fn save_status(
        &mut self,
        analyzer: &AnalyzerStatus,
        cameras: &[(String, DetectStatus)],
    ) -> Result<()> {
        let mut rows = vec![(ANALYZER, serde_json::to_string(analyzer))];
        for (name, status) in cameras {
            rows.push((name, serde_json::to_string(status)));
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM status", [])?;
        for (name, json) in rows {
            tx.prepare_cached("INSERT INTO status VALUES (?, ?)")?
                .execute(params![name, json.unwrap_or_else(|_| "{}".into())])?;
        }
        tx.commit()
    }

    pub fn status(&self) -> Result<(AnalyzerStatus, BTreeMap<String, DetectStatus>)> {
        let mut statement = self.conn.prepare_cached("SELECT name, json FROM status")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut rows: BTreeMap<String, String> = rows.collect::<Result<_>>()?;
        // Another version may have written it; what it does not know is default.
        let analyzer = rows.remove(ANALYZER);
        let analyzer = analyzer.and_then(|json| serde_json::from_str(&json).ok());
        let cameras = rows
            .into_iter()
            .map(|(name, json)| (name, serde_json::from_str(&json).unwrap_or_default()));
        Ok((analyzer.unwrap_or_default(), cameras.collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_fall_into_the_right_place() {
        let mut h = Histogram::default();
        for seconds in [0.001, 0.005, 0.0051, 100.0] {
            h.add(seconds);
        }
        assert_eq!((h.counts[0], h.counts[1], h.counts[16]), (2, 1, 1));
        assert_eq!(h.count(), 4);
    }

    #[test]
    fn status_replaces_the_previous_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        assert_eq!(events.status().unwrap().0, AnalyzerStatus::default());
        let status = AnalyzerStatus {
            inferences: 7,
            ..AnalyzerStatus::default()
        };
        let camera = |name: &str| (name.to_owned(), DetectStatus::default());
        events
            .save_status(&status, &[camera("a"), camera("b")])
            .unwrap();
        events.save_status(&status, &[camera("b")]).unwrap();
        let (analyzer, cameras) = events.status().unwrap();
        assert_eq!(analyzer, status);
        assert_eq!(cameras.keys().collect::<Vec<_>>(), ["b"]);
    }
}
