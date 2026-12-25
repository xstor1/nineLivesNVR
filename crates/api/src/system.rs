//! How busy the computer is, now and during the last day.
//!
//! Measured here every few seconds, kept in memory and saved now and then, so that
//! the charts go on after a restart. The recorder and the analysis report their own
//! share in the status that they store.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Query, State};
use events::{AnalyzerStatus, DetectStatus, Events};
use index::{CameraStatus, Index, RecorderStatus};
use machine::{Cpu, Disk, Fault, Faults, Memory, Process, Volume};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::warn;

use crate::{Failure, HEARTBEAT_MS, Shared, now_ms};

const EVERY: Duration = Duration::from_secs(5);
const EVERY_MS: i64 = 5000;
const DAY_MIN: i64 = 24 * 60;
/// A day.
const KEEP: usize = (DAY_MIN * 60_000 / EVERY_MS) as usize;
/// Ten minutes between savings. Stopping saves, too.
const SAVE_EVERY: u32 = 120;
/// More would not be seen in a chart.
const MOST_POINTS: i64 = 240;
/// Rates of cameras and processes are those of the last minute.
const STATUSES: usize = 13;

/// Measured values in this order, then [`DISK`] for each disk.
const NAMES: [&str; 8] = [
    "cpu",
    "temperature",
    "memory",
    "network",
    "gpu",
    "gpu_memory",
    "decoder",
    "gpu_temperature",
];
const DISK: [&str; 3] = ["busy", "read", "write"];

/// `None` for what could not be measured.
type Values = Vec<Option<f32>>;

/// What the other processes have stored, all from about the same time.
#[derive(Default)]
struct Statuses {
    recorder: RecorderStatus,
    cameras: BTreeMap<String, CameraStatus>,
    analyzer: AnalyzerStatus,
    detects: BTreeMap<String, DetectStatus>,
    own: Process,
    at_ms: i64,
}

/// Directories that share one disk.
struct Place {
    uses: Vec<&'static str>,
    path: PathBuf,
    device: u64,
    volume: Volume,
    last: Option<(Instant, Disk)>,
    faults: Faults,
}

/// An error of a disk, with what is on that disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Failed {
    at_ms: i64,
    uses: Vec<String>,
    kind: Fault,
}

/// So long errors of a disk are shown, and no more than this.
const FAULTS_MS: i64 = 7 * 86_400_000;
const MOST_FAULTS: usize = 100;
/// So long after an error the disk still counts as failing.
const FAILING_MS: i64 = 86_400_000;

/// The file with the history. `columns` says what the values are.
#[derive(Serialize, Deserialize)]
struct Saved {
    columns: Vec<String>,
    samples: VecDeque<(i64, Values)>,
    /// Older versions did not write them.
    #[serde(default)]
    faults: Vec<Failed>,
}

#[derive(Default)]
struct Known {
    /// Empty until measuring begins.
    columns: Vec<String>,
    samples: VecDeque<(i64, Values)>,
    statuses: VecDeque<Statuses>,
    memory_bytes: u64,
    disks: Vec<(Vec<&'static str>, Volume)>,
    /// The latest at the end.
    faults: Vec<Failed>,
}

/// Most losses are short, so a rate of the last minute would frighten or say nothing.
const LOST_MS: i64 = 3_600_000;
const LOSS_STEP_MS: i64 = 30 * 60_000;
const LOSS_STEPS: usize = 48;

#[derive(Default)]
pub struct System(Mutex<Known>);

impl System {
    fn lock(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Blocks. A lost history is a pity but no reason to stop.
    pub fn save(&self, file: &Path) {
        let saved = {
            let known = self.lock();
            if known.columns.is_empty() {
                return;
            }
            Saved {
                columns: known.columns.clone(),
                samples: known.samples.clone(),
                faults: known.faults.clone(),
            }
        };
        if let Err(e) = write(file, &saved) {
            warn!("cannot save the history of the computer: {e}");
        }
    }
}

/// Either the whole new file or the old one is there afterwards.
fn write(file: &Path, saved: &Saved) -> std::io::Result<()> {
    let part = file.with_extension("part");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part)?);
    serde_json::to_writer(&mut out, saved)?;
    out.flush()?;
    std::fs::rename(part, file)
}

/// Errors do not depend on what else is measured.
fn read_faults(file: &Path, now_ms: i64) -> Vec<Failed> {
    let saved = std::fs::read(file).unwrap_or_default();
    let saved = serde_json::from_slice::<Saved>(&saved);
    let mut faults = saved.map(|s| s.faults).unwrap_or_default();
    faults.retain(|f| (0..FAULTS_MS).contains(&(now_ms - f.at_ms)));
    faults
}

/// What was measured in the last day, if the same things are measured now.
fn read(file: &Path, columns: &[String], now_ms: i64) -> VecDeque<(i64, Values)> {
    let text = std::fs::read(file).unwrap_or_default();
    let Ok(saved) = serde_json::from_slice::<Saved>(&text) else {
        return VecDeque::new();
    };
    if saved.columns != columns {
        return VecDeque::new();
    }
    let mut samples = saved.samples;
    let mut last = now_ms - DAY_MIN * 60_000;
    // Ordered, because reading stops at the first one that is too old.
    samples.retain(|(at, _)| {
        let good = *at > last && *at <= now_ms;
        if good {
            last = *at;
        }
        good
    });
    while samples.len() > KEEP {
        samples.pop_front();
    }
    samples
}

/// Amount per second between two counts. `None` if the counter began again.
fn rate(now: u64, before: u64, ms: i64) -> Option<f64> {
    let more = now.checked_sub(before)?;
    (ms > 0).then_some(more as f64 * 1000.0 / ms as f64)
}

fn places(directories: Vec<(&'static str, PathBuf)>) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for (name, path) in directories {
        let Some(volume) = Volume::of(&path) else {
            continue;
        };
        match places.iter_mut().find(|p| p.device == volume.device) {
            Some(place) => place.uses.push(name),
            None => places.push(Place {
                uses: vec![name],
                path,
                device: volume.device,
                volume,
                last: None,
                faults: Faults::of(volume.device),
            }),
        }
    }
    places
}

/// Measures for ever.
pub async fn watch(app: Shared) {
    let config = app.config();
    let storage = &config.storage;
    let mut directories = vec![
        ("recordings", storage.recordings.clone()),
        ("data", storage.data.clone()),
    ];
    directories.extend(storage.exports.clone().map(|path| ("exports", path)));
    let mut places = places(directories);
    let disks = places.iter().map(|p| p.uses.join("+"));
    let columns: Vec<_> = NAMES.map(String::from).into_iter().chain(disks).collect();
    let file = storage.system_history();
    let samples = read(&file, &columns, now_ms());
    {
        let mut known = app.system.lock();
        (known.columns, known.samples) = (columns, samples);
        known.faults = read_faults(&file, now_ms());
    }
    let mut unsaved = 0;
    let mut cpu = Cpu::read();
    let mut ticks = tokio::time::interval(EVERY);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let statuses = statuses(&app).await;
        let network = {
            let known = app.system.lock();
            known
                .statuses
                .back()
                .and_then(|before| received(&statuses, before))
        };
        let now = Cpu::read();
        let busy = now.zip(cpu).and_then(|(now, before)| now.since(&before));
        cpu = now;
        let memory = Memory::read();
        let alive = statuses.at_ms - statuses.analyzer.heartbeat_ms < HEARTBEAT_MS;
        let card = if alive {
            statuses.analyzer.usage
        } else {
            machine::Card::default()
        };
        let mut values = vec![
            busy,
            machine::temperature(),
            memory.map(|m| m.used as f64),
            network,
            card.busy,
            card.memory_used.map(|bytes| bytes as f64),
            card.decoder,
            card.temperature,
        ];
        for place in &mut places {
            values.extend(place.measure());
        }
        {
            let mut known = app.system.lock();
            known.memory_bytes = memory.map_or(0, |m| m.total);
            known.disks = places.iter().map(|p| (p.uses.clone(), p.volume)).collect();
            for place in &mut places {
                known.failed(statuses.at_ms, &place.uses, place.faults.new_ones());
            }
            let values = values.into_iter().map(|v| v.map(|v| v as f32)).collect();
            known.add(statuses, values);
        }
        unsaved += 1;
        if unsaved >= SAVE_EVERY {
            unsaved = 0;
            let (app, file) = (app.clone(), file.clone());
            tokio::task::spawn_blocking(move || app.system.save(&file));
        }
    }
}

/// Bits per second from all cameras.
fn received(now: &Statuses, before: &Statuses) -> Option<f64> {
    let ms = now.recorder.heartbeat_ms - before.recorder.heartbeat_ms;
    if now.recorder.started_ms != before.recorder.started_ms {
        return None;
    }
    let sum = |s: &Statuses| s.cameras.values().map(|c| c.bytes).sum::<u64>();
    rate(sum(now), sum(before), ms).map(|bytes| bytes * 8.0)
}

impl Place {
    fn measure(&mut self) -> [Option<f64>; 3] {
        self.volume = Volume::of(&self.path).unwrap_or(self.volume);
        let now = Disk::read(self.device).map(|disk| (Instant::now(), disk));
        let before = std::mem::replace(&mut self.last, now);
        let Some(((at, now), (since, before))) = now.zip(before) else {
            return [None; 3];
        };
        let ms = (at - since).as_millis() as i64;
        [
            rate(now.busy_ms, before.busy_ms, ms).map(|ms| (ms / 1000.0).min(1.0)),
            rate(now.read_bytes, before.read_bytes, ms),
            rate(now.written_bytes, before.written_bytes, ms),
        ]
    }
}

impl Known {
    fn failed(&mut self, at_ms: i64, uses: &[&str], kinds: Vec<Fault>) {
        for kind in kinds {
            warn!(?kind, "an error of the disk with {}", uses.join(", "));
            let uses = uses.iter().map(|u| (*u).to_owned()).collect();
            self.faults.push(Failed { at_ms, uses, kind });
        }
        self.faults.retain(|f| at_ms - f.at_ms < FAULTS_MS);
        let many = self.faults.len().saturating_sub(MOST_FAULTS);
        self.faults.drain(..many);
    }

    /// Why a disk should be looked at now, and since when.
    fn failing(&self, now_ms: i64) -> Option<(i64, String)> {
        let last = self.faults.last()?;
        if now_ms - last.at_ms >= FAILING_MS {
            return None;
        }
        let what = match last.kind {
            Fault::Timeout => "did not answer in time",
            Fault::Media => "could not read or write a part of it",
            Fault::Link => "sent something broken, often because of its cable",
            Fault::Files => "has an error in its file system",
        };
        let text = format!(
            "The disk with {} {what}. Copy what matters to another one and have it checked.",
            last.uses.join(", ")
        );
        Some((last.at_ms, text))
    }

    fn add(&mut self, statuses: Statuses, values: Values) {
        if self.samples.len() >= KEEP {
            self.samples.pop_front();
        }
        if self.statuses.len() == STATUSES {
            self.statuses.pop_front();
        }
        self.samples.push_back((statuses.at_ms, values));
        self.statuses.push_back(statuses);
    }

    /// Averages of equal parts of time. Parts start at multiples of their
    /// length, so that points stay in place when time goes on.
    fn series(&self, column: usize, from_ms: i64, step_ms: i64, points: usize) -> Vec<Value> {
        let mut sums = vec![(0.0, 0u32); points];
        for (at, values) in self.samples.iter().rev() {
            if *at < from_ms {
                break;
            }
            let part = usize::try_from((at - from_ms) / step_ms).unwrap_or(usize::MAX);
            let value = values.get(column).copied().flatten();
            if let (Some((sum, count)), Some(value)) = (sums.get_mut(part), value) {
                *sum += f64::from(value);
                *count += 1;
            }
        }
        let mean = |(sum, count): (f64, u32)| (count > 0).then(|| sum / f64::from(count));
        sums.into_iter().map(|s| short(mean(s))).collect()
    }

    fn last(&self, column: usize) -> Value {
        let values = self.samples.back().map(|(_, values)| values);
        let value = values.and_then(|v| v.get(column).copied().flatten());
        short(value.map(f64::from))
    }

    /// Of the processor, the graphics card and the disk with the recordings.
    fn load(&self) -> Value {
        let column = |name| NAMES.iter().position(|n| *n == name);
        let last = |column: Option<usize>| column.map_or(Value::Null, |c| self.last(c));
        let disk = self
            .disks
            .iter()
            .position(|(uses, _)| uses.contains(&"recordings"));
        json!({
            "cpu": last(column("cpu")),
            "gpu": last(column("gpu")),
            "disk": last(disk.map(|i| NAMES.len() + i * DISK.len())),
        })
    }

    /// The newest report and the oldest one of the same run of the process.
    fn span(&self, same: impl Fn(&Statuses, &Statuses) -> bool) -> Option<[&Statuses; 2]> {
        let now = self.statuses.back()?;
        let before = self.statuses.iter().find(|s| same(s, now))?;
        Some([now, before])
    }
}

/// No more digits than can be seen.
fn short(value: Option<f64>) -> Value {
    match value {
        Some(v) if v < 1000.0 => json!((v * 1000.0).round() / 1000.0),
        Some(v) => json!(v.round() as i64),
        None => Value::Null,
    }
}

async fn statuses(app: &Shared) -> Statuses {
    let names: Vec<_> = app.cameras().iter().map(|c| c.name.clone()).collect();
    let recorded = app.index.query(move |index: &Index| {
        let cameras = names
            .iter()
            .map(|n| Ok((n.clone(), index.camera_status(n)?.unwrap_or_default())))
            .collect::<index::Result<BTreeMap<_, _>>>()?;
        Ok((index.recorder_status()?.unwrap_or_default(), cameras))
    });
    let (recorder, cameras) = recorded.await.unwrap_or_default();
    let (analyzer, detects) = if app.config().detect.enabled {
        app.events.query(Events::status).await.unwrap_or_default()
    } else {
        Default::default()
    };
    Statuses {
        recorder,
        cameras,
        analyzer,
        detects,
        own: Process::own(),
        at_ms: now_ms(),
    }
}

/// Why a disk should be looked at, for a message, with the time of the last error.
pub fn failing(app: &Shared) -> Option<(i64, String)> {
    app.system.lock().failing(now_ms())
}

/// The shares for the menu, each `null` while unknown.
pub fn load(app: &Shared) -> Value {
    app.system.lock().load()
}

#[derive(Deserialize)]
pub struct Window {
    minutes: i64,
}

pub async fn system(
    State(app): State<Shared>,
    Query(window): Query<Window>,
) -> Result<Json<Value>, Failure> {
    let names: Vec<_> = app.cameras().iter().map(|c| c.name.clone()).collect();
    let since = now_ms() - LOST_MS;
    let lost = move |index: &index::Index| names.iter().map(|n| index.lost(n, since)).collect();
    // The rest of the page does not need the database.
    let lost: Vec<i64> = app.index.query(lost).await.unwrap_or_default();
    let known = app.system.lock();
    let window_ms = window.minutes.clamp(5, DAY_MIN) * 60_000;
    let step_ms = (window_ms / MOST_POINTS).max(EVERY_MS);
    let points = window_ms / step_ms;
    let to_ms = (now_ms() / step_ms + 1) * step_ms;
    let from_ms = to_ms - points * step_ms;
    let series = |column| known.series(column, from_ms, step_ms, points as usize);
    let pack = |names: &[&str], first: usize, value: &dyn Fn(usize) -> Value| -> Value {
        let named = names.iter().enumerate();
        named
            .map(|(i, name)| ((*name).to_owned(), value(first + i)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let disks: Vec<_> = known
        .disks
        .iter()
        .enumerate()
        .map(|(i, (uses, volume))| {
            let first = NAMES.len() + i * DISK.len();
            json!({
                "uses": uses,
                "total_bytes": volume.total,
                "free_bytes": volume.free,
                "faults": faults(&known, uses),
                "now": pack(&DISK, first, &|c| known.last(c)),
                "series": pack(&DISK, first, &|c| json!(series(c))),
            })
        })
        .collect();
    let analyzer = known.statuses.back().map(|s| &s.analyzer);
    let card = analyzer.filter(|a| !a.card.is_empty()).map(|a| {
        json!({
            "name": a.card,
            "memory_bytes": a.usage.memory_total,
            "watts": short(a.usage.watts),
        })
    });
    Ok(Json(json!({
        "from_ms": from_ms,
        "step_ms": step_ms,
        "processors": machine::processors(),
        "memory_bytes": known.memory_bytes,
        "card": card,
        "now": pack(&NAMES, 0, &|c| known.last(c)),
        "series": pack(&NAMES, 0, &|c| json!(series(c))),
        "disks": disks,
        "processes": processes(&known, app.config().detect.enabled),
        "cameras": cameras(&known, &app, &lost),
        "buffer": buffer(&known),
    })))
}

/// The fullest that the memory of any camera was while it waited for the disk.
fn buffer(known: &Known) -> Option<Value> {
    let now = known.statuses.back()?;
    let recorder = &now.recorder;
    if now.at_ms - recorder.heartbeat_ms >= HEARTBEAT_MS {
        return None;
    }
    let cameras = now.cameras.values();
    let worst = cameras.max_by(|a, b| a.fullest.total_cmp(&b.fullest))?;
    Some(json!({
        "since_ms": recorder.started_ms,
        "fullest": short(Some(worst.fullest)),
        "at_ms": worst.fullest_ms,
    }))
}

fn processes(known: &Known, analysed: bool) -> Vec<Value> {
    /// With when it started and when that was reported.
    type Report = fn(&Statuses) -> (Process, i64, i64);
    let kinds: [(&str, Report); 3] = [
        ("record", |s| {
            let r = &s.recorder;
            (r.process, r.started_ms, r.heartbeat_ms)
        }),
        ("analyze", |s| {
            let a = &s.analyzer;
            (a.process, a.started_ms, a.heartbeat_ms)
        }),
        ("api", |s| (s.own, 0, s.at_ms)),
    ];
    kinds
        .iter()
        .filter(|(name, _)| analysed || *name != "analyze")
        .filter_map(|(name, report)| {
            let [now, before] = known.span(|a, b| report(a).1 == report(b).1)?;
            let ((process, _, at), (old, _, since)) = (report(now), report(before));
            let running = now.at_ms - at < HEARTBEAT_MS;
            // Of the whole computer, as in the chart.
            let share = rate(process.cpu_ms, old.cpu_ms, at - since)
                .map(|ms| ms / 1000.0 / machine::processors() as f64);
            Some(json!({
                "name": name,
                "running": running,
                "cpu": short(share.filter(|_| running)),
                "memory_bytes": running.then_some(process.memory_bytes),
            }))
        })
        .collect()
}

/// The errors of one disk in the last week.
fn faults(known: &Known, uses: &[&str]) -> Option<Value> {
    let own = |f: &&Failed| f.uses.iter().any(|u| uses.contains(&u.as_str()));
    let count = known.faults.iter().filter(own).count();
    let last = known.faults.iter().rfind(own)?;
    Some(json!({ "count": count, "last_ms": last.at_ms, "kind": last.kind }))
}

/// Packets lost by every camera in each half hour of the last day.
pub async fn losses(State(app): State<Shared>) -> Result<Json<Value>, Failure> {
    let list = app.cameras();
    let names: Vec<_> = list.iter().map(|c| c.name.clone()).collect();
    let from_ms = (now_ms() / LOSS_STEP_MS + 1 - LOSS_STEPS as i64) * LOSS_STEP_MS;
    let ask = move |index: &index::Index| {
        let one = |name: &String| index.lost_by(name, from_ms, LOSS_STEP_MS);
        names.iter().map(one).collect()
    };
    let found: Vec<Vec<(i64, i64)>> = app.index.query(ask).await?;
    let cameras = list.iter().zip(found).map(|(camera, found)| {
        let mut lost = [0; LOSS_STEPS];
        for (step, packets) in found {
            // The clock of a camera may be ahead.
            let place = usize::try_from(step).ok().and_then(|s| lost.get_mut(s));
            if let Some(place) = place {
                *place = packets;
            }
        }
        json!({ "name": camera.name, "title": camera.title, "lost": lost.as_slice() })
    });
    let cameras: Vec<_> = cameras.collect();
    Ok(Json(
        json!({ "from_ms": from_ms, "step_ms": LOSS_STEP_MS, "cameras": cameras }),
    ))
}

fn cameras(known: &Known, app: &Shared, lost: &[i64]) -> Vec<Value> {
    let recorder = known.span(|a, b| a.recorder.started_ms == b.recorder.started_ms);
    let analyzer = known.span(|a, b| a.analyzer.started_ms == b.analyzer.started_ms);
    let recorder = recorder.filter(|[now, _]| now.at_ms - now.recorder.heartbeat_ms < HEARTBEAT_MS);
    let analyzer = analyzer.filter(|[now, _]| now.at_ms - now.analyzer.heartbeat_ms < HEARTBEAT_MS);
    let cameras = app.cameras();
    cameras
        .iter()
        .enumerate()
        .map(|(number, camera)| {
            let recorded = |value: fn(&CameraStatus) -> u64| {
                let [now, before] = recorder?;
                let of = |s: &Statuses| s.cameras.get(&camera.name).map(value);
                let ms = now.recorder.heartbeat_ms - before.recorder.heartbeat_ms;
                rate(of(now)?, of(before)?, ms)
            };
            let analysed = |value: fn(&DetectStatus) -> u64| {
                camera.detect.as_ref()?;
                let [now, before] = analyzer?;
                let of = |s: &Statuses| s.detects.get(&camera.name).map(value);
                let ms = now.analyzer.heartbeat_ms - before.analyzer.heartbeat_ms;
                rate(of(now)?, of(before)?, ms)
            };
            json!({
                "name": camera.name,
                "title": camera.title,
                "fps": short(recorded(|c| c.frames)),
                "bits_per_s": short(recorded(|c| c.bytes).map(|b| b * 8.0)),
                "lost": lost.get(number),
                "watched_fps": short(analysed(|d| d.selected)),
                "model_fps": short(analysed(|d| d.detected)),
                "dropped_fps": short(analysed(|d| {
                    d.dropped_queue + d.dropped_memory + d.dropped_late + d.dropped_error
                })),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statuses(at_ms: i64, started_ms: i64, frames: u64, cpu_ms: u64) -> Statuses {
        let camera = CameraStatus {
            frames,
            bytes: frames * 1000,
            ..CameraStatus::default()
        };
        Statuses {
            recorder: RecorderStatus {
                started_ms,
                heartbeat_ms: at_ms,
                process: Process {
                    cpu_ms,
                    memory_bytes: 5,
                },
                ..RecorderStatus::default()
            },
            cameras: [("cam".to_owned(), camera)].into(),
            at_ms,
            ..Statuses::default()
        }
    }

    #[test]
    fn points_are_averages_and_gaps_stay_empty() {
        let mut known = Known::default();
        for (at, value) in [(1000, 9.0), (10_000, 1.0), (15_000, 2.0), (30_000, 4.0)] {
            known.add(statuses(at, 1, 0, 0), vec![Some(value), None]);
        }
        let points = known.series(0, 10_000, 10_000, 3);
        assert_eq!(json!(points), json!([1.5, null, 4.0]));
        assert_eq!(json!(known.series(1, 10_000, 10_000, 1)), json!([null]));
        assert_eq!(known.last(0), json!(4.0));
        assert_eq!(known.last(1), Value::Null);
        assert_eq!(known.last(9), Value::Null);
    }

    #[test]
    fn the_fullest_buffer_of_all_cameras_is_shown() {
        let mut known = Known::default();
        assert_eq!(buffer(&known), None);
        let mut now = statuses(20_000, 1000, 0, 0);
        let full = CameraStatus {
            fullest: 0.12,
            fullest_ms: 15_000,
            ..CameraStatus::default()
        };
        now.cameras.insert("other".into(), full);
        known.add(now, vec![]);
        let expected = json!({ "since_ms": 1000, "fullest": 0.12, "at_ms": 15_000 });
        assert_eq!(buffer(&known), Some(expected));
        // The recorder does not run any more.
        let mut old = statuses(21_000, 1000, 0, 0);
        old.at_ms += HEARTBEAT_MS;
        known.add(old, vec![]);
        assert_eq!(buffer(&known), None);
    }

    #[test]
    fn history_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("system.json");
        let columns = |disk: &str| vec!["cpu".to_owned(), disk.to_owned()];
        let system = System::default();
        // Nothing was measured, so an older file must stay.
        system.save(&file);
        assert!(!file.exists());
        let day = DAY_MIN * 60_000;
        {
            let mut known = system.lock();
            known.columns = columns("recordings");
            for at in [1000, 2000, day, day - 5, day + 9000] {
                known.add(statuses(at, 1, 0, 0), vec![Some(0.5), None]);
            }
        }
        system.save(&file);
        // Too old, out of order and from the future are left out.
        let samples = read(&file, &columns("recordings"), day + 1500);
        let half = vec![Some(0.5), None];
        assert_eq!(samples, [(2000, half.clone()), (day, half)]);
        assert!(read(&file, &columns("data"), day + 1500).is_empty());
        std::fs::write(&file, "{\"columns\":[").unwrap();
        assert!(read(&file, &columns("recordings"), day).is_empty());
    }

    #[test]
    fn a_failing_disk_is_known_for_a_week_and_told_for_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("system.json");
        let system = System::default();
        let day = 86_400_000;
        {
            let mut known = system.lock();
            known.columns = vec!["cpu".to_owned()];
            assert_eq!(known.failing(0), None);
            known.failed(1000, &["recordings", "exports"], vec![Fault::Timeout; 3]);
            known.failed(2000, &["data"], vec![]);
            let (at_ms, text) = known.failing(day).unwrap();
            assert_eq!(at_ms, 1000);
            assert!(text.starts_with("The disk with recordings, exports did not answer"));
            assert_eq!(known.failing(day + 1000), None);
            let shown = json!({ "count": 3, "last_ms": 1000, "kind": "timeout" });
            assert_eq!(faults(&known, &["recordings"]), Some(shown));
            assert_eq!(faults(&known, &["data"]), None);
        }
        system.save(&file);
        assert_eq!(read_faults(&file, 6 * day).len(), 3);
        assert_eq!(read_faults(&file, 8 * day), []);
        std::fs::write(&file, r#"{"columns":["cpu"],"samples":[[1000,[0.5]]]}"#).unwrap();
        assert_eq!(read_faults(&file, 2000), []);
        assert_eq!(
            read(&file, &["cpu".to_owned()], 2000).len(),
            1,
            "of an older version"
        );
        let mut known = Known::default();
        known.failed(0, &["data"], vec![Fault::Files; 500]);
        assert_eq!(known.faults.len(), MOST_FAULTS);
    }

    #[test]
    fn memory_is_bounded() {
        let mut known = Known::default();
        for at in 0..KEEP as i64 + 5 {
            known.add(statuses(at, 1, 0, 0), vec![]);
        }
        assert_eq!(
            (known.samples.len(), known.statuses.len()),
            (KEEP, STATUSES)
        );
        assert_eq!(known.samples[0].0, 5);
    }

    #[test]
    fn a_process_that_started_again_counts_from_then() {
        let mut known = Known::default();
        known.add(statuses(0, 1, 500, 90_000), vec![]);
        known.add(statuses(5000, 2, 10, 1000), vec![]);
        known.add(statuses(15_000, 2, 160, 2000), vec![]);
        let [now, before] = known
            .span(|a, b| a.recorder.started_ms == b.recorder.started_ms)
            .unwrap();
        assert_eq!((now.at_ms, before.at_ms), (15_000, 5000));
        // 150 frames of 1000 bytes in ten seconds.
        assert_eq!(received(now, before), Some(120_000.0));
        assert_eq!(received(now, &known.statuses[0]), None);
        let list = processes(&known, false);
        let share = 0.1 / machine::processors() as f64;
        assert_eq!(list[0]["cpu"], short(Some(share)));
        assert_eq!(list[0]["memory_bytes"], 5);
        assert_eq!(list.len(), 2, "the analysis is switched off");
    }

    #[test]
    fn the_menu_shows_the_disk_with_the_recordings() {
        let mut known = Known::default();
        assert_eq!(
            known.load(),
            json!({ "cpu": null, "gpu": null, "disk": null })
        );
        let volume = Volume {
            device: 1,
            total: 2,
            free: 1,
        };
        known.disks = vec![(vec!["data"], volume), (vec!["recordings"], volume)];
        let mut values = vec![None; NAMES.len() + 2 * DISK.len()];
        values[0] = Some(0.25);
        values[NAMES.len()] = Some(0.5);
        values[NAMES.len() + DISK.len()] = Some(0.75);
        known.add(statuses(1000, 1, 0, 0), values);
        assert_eq!(
            known.load(),
            json!({ "cpu": 0.25, "gpu": null, "disk": 0.75 })
        );
    }

    #[test]
    fn directories_on_one_disk_are_one_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        let missing = dir.path().join("none");
        let places = places(vec![
            ("recordings", path.clone()),
            ("data", missing),
            ("exports", path),
        ]);
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].uses, ["recordings", "exports"]);
    }
}
