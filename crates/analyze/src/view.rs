//! Notices that a camera shows something else than usual: it is covered, or somebody has
//! turned it. The numbers here were measured, see docs/adr/0021-views.md.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use events::DetectState;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::state::{CameraState, State};
use crate::thumbnail::Raw;

const COLUMNS: usize = 64;
const ROWS: usize = 36;
/// Each cell is compared with those around it, so far in every direction.
const REACH: usize = 3;
/// Differences in brightness below this are noise.
const FLAT: f32 = 4.0;
/// Of the values that are kept, as one byte each.
const SCALE: f32 = 32.0;
/// Added on both sides, so that two pictures of nothing are alike.
const NOTHING: f32 = 0.02 * (COLUMNS * ROWS) as f32 * SCALE * SCALE;

/// Less alike than this to everything known, and it is another view.
const STRANGE: f32 = 0.35;
/// More alike than this, and nothing new is learnt from it.
const SAME: f32 = 0.8;
/// Day, night, lamps, snow. The one that was not seen for the longest time gives way.
const MOST_VIEWS: usize = 32;

const LOOK_EVERY: Duration = Duration::from_secs(30);
const LOOKS_A_DAY: u32 = 2880;
/// Five minutes without a break. Somebody who stands in front of it goes away.
const SURE: u32 = 10;
/// How long a new camera is only learnt: everything a day brings.
const LEARN: u32 = LOOKS_A_DAY;
/// After a day it was meant so, or nobody minds.
const ACCEPT: u32 = LOOKS_A_DAY;
/// When nothing important has changed.
const SAVE_EVERY: u32 = 120;
const NEXT_WITHIN: Duration = Duration::from_secs(3);

/// The edges and patterns in a picture, no matter how bright it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Shape(Vec<i8>);

impl Shape {
    /// From the brightness of each pixel, line by line.
    pub fn of(width: usize, height: usize, luma: &[u8]) -> Option<Self> {
        if width < COLUMNS || height < ROWS || luma.len() < width * height {
            return None;
        }
        let edge = |i: usize, length: usize, parts: usize| i * length / parts;
        let mut cells = Vec::with_capacity(COLUMNS * ROWS);
        for row in 0..ROWS {
            let (top, bottom) = (edge(row, height, ROWS), edge(row + 1, height, ROWS));
            for column in 0..COLUMNS {
                let left = edge(column, width, COLUMNS);
                let right = edge(column + 1, width, COLUMNS);
                let lines = luma.chunks_exact(width).take(bottom).skip(top);
                let pixels = lines.flat_map(|line| line.get(left..right).unwrap_or_default());
                let sum: u32 = pixels.map(|p| u32::from(*p)).sum();
                let count = (right - left) * (bottom - top);
                cells.push(sum as f32 / count as f32);
            }
        }
        let around = blurred(&cells);
        let differs: Vec<f32> = cells.iter().zip(&around).map(|(c, a)| c - a).collect();
        let squares: Vec<f32> = differs.iter().map(|d| d * d).collect();
        let spread = blurred(&squares);
        let value = |(d, s): (&f32, &f32)| {
            #[allow(clippy::cast_possible_truncation, reason = "clamped")]
            let value = (SCALE * d / (s.max(0.0).sqrt() + FLAT)).clamp(-127.0, 127.0) as i8;
            value
        };
        Some(Self(differs.iter().zip(&spread).map(value).collect()))
    }

    /// 1 for the same, 0 for two that have nothing in common.
    pub fn alike(&self, other: &Self) -> f32 {
        let product = |a: &Self, b: &Self| -> f32 {
            let pairs = a.0.iter().zip(&b.0);
            pairs
                .map(|(a, b)| i32::from(*a) * i32::from(*b))
                .sum::<i32>() as f32
        };
        (2.0 * product(self, other) + NOTHING)
            / (product(self, self) + product(other, other) + NOTHING)
    }
}

/// The average around each cell. At the edge the outermost cells count again.
fn blurred(cells: &[f32]) -> Vec<f32> {
    let line = |get: &dyn Fn(usize) -> f32, length: usize| -> Vec<f32> {
        let at = |i: usize| get(i.saturating_sub(REACH).min(length - 1));
        let sum = |i: usize| (i..=i + 2 * REACH).map(at).sum::<f32>();
        (0..length)
            .map(|i| sum(i) / (2 * REACH + 1) as f32)
            .collect()
    };
    let get = |cells: &[f32], i: usize| cells.get(i).copied().unwrap_or_default();
    let mut across = Vec::with_capacity(cells.len());
    for row in 0..ROWS {
        across.extend(line(&|column| get(cells, row * COLUMNS + column), COLUMNS));
    }
    let mut result = vec![0.0; cells.len()];
    for column in 0..COLUMNS {
        let down = line(&|row| get(&across, row * COLUMNS + column), ROWS);
        for (row, value) in down.into_iter().enumerate() {
            if let Some(cell) = result.get_mut(row * COLUMNS + column) {
                *cell = value;
            }
        }
    }
    result
}

/// What one camera usually shows.
#[derive(Default)]
struct Memory {
    /// The one that was seen last is the last.
    views: Vec<Shape>,
    /// How often it was looked at, up to [`LEARN`].
    looks: u32,
    /// How often in a row it was strange, and since when.
    strange: u32,
    since_ms: i64,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    views: Vec<String>,
    looks: u32,
    strange: u32,
    since_ms: i64,
}

impl Memory {
    /// Nothing is known if the file is missing or damaged. Then it is learnt again.
    fn load(path: &Path) -> Self {
        let read = || -> Result<Self> {
            let stored: Stored = serde_json::from_str(&std::fs::read_to_string(path)?)?;
            let mut views = Vec::new();
            for text in &stored.views {
                let cells = BASE64_STANDARD.decode(text)?;
                anyhow::ensure!(cells.len() == COLUMNS * ROWS, "a view of another size");
                views.push(Shape(cells.into_iter().map(u8::cast_signed).collect()));
            }
            Ok(Self {
                views,
                looks: stored.looks,
                strange: stored.strange,
                since_ms: stored.since_ms,
            })
        };
        if !path.exists() {
            return Self::default();
        }
        read().unwrap_or_else(|e| {
            warn!("cannot read what a camera usually shows, it is learnt again: {e:#}");
            Self::default()
        })
    }

    fn save(&self, path: &Path) -> Result<()> {
        let text = |shape: &Shape| {
            let bytes: Vec<u8> = shape.0.iter().map(|v| v.cast_unsigned()).collect();
            BASE64_STANDARD.encode(bytes)
        };
        let stored = Stored {
            views: self.views.iter().map(text).collect(),
            looks: self.looks,
            strange: self.strange,
            since_ms: self.since_ms,
        };
        config::write_private(path, &serde_json::to_string(&stored)?)
            .with_context(|| path.display().to_string())
    }

    /// Since when it shows something else than usual.
    fn unusual(&self) -> Option<i64> {
        (self.strange >= SURE).then_some(self.since_ms)
    }

    fn learn(&mut self, shape: Shape) {
        if self.views.len() >= MOST_VIEWS {
            self.views.remove(0);
        }
        self.views.push(shape);
    }

    /// Whoever turned the camera says that it is right. How it looks from there at night
    /// is not known yet, so a day is learnt again.
    fn accept(&mut self, shape: Shape) {
        self.strange = 0;
        self.looks = 0;
        self.learn(shape);
    }

    /// Returns whether something changed that should not be forgotten.
    fn look(&mut self, shape: Shape, now_ms: i64) -> bool {
        let known = self.views.iter().map(|v| v.alike(&shape)).enumerate();
        let best = known.max_by(|a, b| a.1.total_cmp(&b.1));
        let (nearest, likeness) = best.unwrap_or((0, 0.0));
        let was = self.unusual().is_some();
        if self.looks >= LEARN && likeness < STRANGE {
            if self.strange == 0 {
                self.since_ms = now_ms;
            }
            self.strange += 1;
            if self.strange >= ACCEPT {
                self.accept(shape);
            }
            return was != self.unusual().is_some();
        }
        self.looks = (self.looks + 1).min(LEARN);
        self.strange = 0;
        if likeness < SAME {
            self.learn(shape);
            return true;
        }
        let seen = self.views.remove(nearest);
        self.views.push(seen);
        was
    }
}

struct Watched {
    camera: Arc<CameraState>,
    path: PathBuf,
    memory: Memory,
    looked: Option<Instant>,
    unsaved: u32,
}

/// Looks at the cameras in turn, in a thread of its own.
pub struct Watcher(Vec<Watched>);

impl Watcher {
    /// One file for each of these cameras in `directory`.
    pub fn new(directory: &Path, state: &State, names: &[String]) -> Self {
        if let Err(e) = std::fs::create_dir_all(directory) {
            warn!("cannot remember what the cameras usually show: {e}");
        }
        let cameras = state.cameras.iter().filter(|c| names.contains(&c.name));
        let watched = cameras.map(|camera| {
            let path = directory.join(format!("{}.json", camera.name));
            let memory = Memory::load(&path);
            // Known at once, so that nobody is told that it is over.
            camera.update(|s| s.unusual_ms = memory.unusual());
            Watched {
                camera: camera.clone(),
                path,
                memory,
                looked: None,
                unsaved: 0,
            }
        });
        Self(watched.collect())
    }

    pub fn run(&mut self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            for one in &mut self.0 {
                let accept = one.camera.view_is_right();
                let due = one.looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY);
                if (due || accept) && one.camera.get().state == DetectState::Running {
                    one.looked = Some(Instant::now());
                    let picture = one.camera.ask().recv_timeout(NEXT_WITHIN).ok();
                    if let Some(picture) = picture {
                        if accept {
                            one.camera.view_learnt();
                        }
                        one.look(&picture, accept, receive::now_ms());
                    }
                }
                if stop.load(Ordering::Relaxed) {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

impl Watched {
    fn look(&mut self, picture: &Raw, accept: bool, now_ms: i64) {
        let Some(shape) = Shape::of(picture.width, picture.height, &picture.data) else {
            return;
        };
        let before = self.memory.unusual();
        let changed = if accept {
            self.memory.accept(shape);
            true
        } else {
            self.memory.look(shape, now_ms)
        };
        let after = self.memory.unusual();
        if before.is_some() != after.is_some() {
            let how = if after.is_some() {
                "something else than usual"
            } else {
                "what is usual again"
            };
            info!(camera = %self.camera.name, "the camera shows {how}");
        }
        self.camera.update(|s| s.unusual_ms = after);
        self.unsaved += 1;
        if changed || self.unsaved >= SAVE_EVERY {
            self.unsaved = 0;
            if let Err(e) = self.memory.save(&self.path) {
                warn!("cannot remember what a camera usually shows: {e:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpu::Colour;

    use super::*;

    const SIZE: (usize, usize) = (640, 360);

    /// Boxes of different brightness, moved to the side by some pixels.
    fn scene(moved: usize, light: f32) -> Vec<u8> {
        let (width, height) = SIZE;
        let brightness = |x: usize, y: usize| {
            let (x, y) = ((x + moved) / 37, y / 29);
            let mixed = (x * 7919 + y * 104_729 + x * y * 31) % 211;
            (20.0 + mixed as f32 * light) as u8
        };
        (0..height)
            .flat_map(|y| (0..width).map(move |x| brightness(x, y)))
            .collect()
    }

    fn shape(luma: &[u8]) -> Shape {
        Shape::of(SIZE.0, SIZE.1, luma).unwrap()
    }

    #[test]
    fn light_does_not_matter_but_the_place_does() {
        let usual = shape(&scene(0, 1.0));
        assert!(usual.alike(&usual) > 0.999);
        assert!(usual.alike(&shape(&scene(0, 0.5))) > SAME);
        // Turned by a twentieth and by a fifth of the picture.
        for moved in [32, 128] {
            let likeness = usual.alike(&shape(&scene(moved, 1.0)));
            assert!(likeness < STRANGE, "{moved}: {likeness}");
        }
        let covered = shape(&vec![12; SIZE.0 * SIZE.1]);
        assert!(usual.alike(&covered) < 0.2);
        assert!(covered.alike(&shape(&vec![200; SIZE.0 * SIZE.1])) > 0.999);
        // Sizes that do not fit are no reason to end.
        assert_eq!(Shape::of(640, 360, &[0; 100]), None);
        assert_eq!(Shape::of(32, 18, &[0; 1000]), None);
        assert!(Shape::of(641, 361, &vec![0; 641 * 361]).is_some());
    }

    /// Looks so often and tells since which look it was unusual at the end.
    fn look(memory: &mut Memory, luma: &[u8], from: u32, times: u32) -> Option<i64> {
        let shape = shape(luma);
        for i in 0..times {
            memory.look(shape.clone(), i64::from(from + i));
        }
        memory.unusual()
    }

    #[test]
    fn a_covered_camera_is_noticed_after_five_minutes() {
        let (day, night) = (scene(0, 1.0), scene(300, 1.0));
        let covered = vec![12; SIZE.0 * SIZE.1];
        let mut memory = Memory::default();
        // Everything is new on the first day.
        assert_eq!(look(&mut memory, &day, 0, LEARN / 2), None);
        assert_eq!(look(&mut memory, &night, 0, LEARN / 2), None);
        assert_eq!(memory.views.len(), 2);
        // Somebody stands in front of it for a while.
        assert_eq!(look(&mut memory, &covered, 0, SURE - 1), None);
        assert_eq!(look(&mut memory, &day, 0, 1), None);
        assert_eq!(look(&mut memory, &covered, 100, SURE - 1), None);
        assert_eq!(look(&mut memory, &covered, 200, 1), Some(100));
        // It is over at once when it is uncovered, and was not learnt.
        assert_eq!(look(&mut memory, &night, 0, 1), None);
        assert_eq!(memory.views.len(), 2);
    }

    #[test]
    fn a_new_view_is_accepted_after_a_day_or_when_somebody_says_so() {
        let (old, new) = (scene(0, 1.0), scene(300, 1.0));
        let mut memory = Memory::default();
        look(&mut memory, &old, 0, LEARN);
        assert_eq!(look(&mut memory, &new, 7, ACCEPT - 1), Some(7));
        assert_eq!(look(&mut memory, &new, 0, 1), None);
        assert_eq!(look(&mut memory, &new, 0, LEARN), None);
        let newer = scene(150, 1.0);
        assert_eq!(look(&mut memory, &newer, 9, SURE), Some(9));
        memory.accept(shape(&newer));
        assert_eq!(look(&mut memory, &newer, 0, 2 * SURE), None);
        assert_eq!(look(&mut memory, &old, 0, 2 * SURE), None, "still known");
    }

    #[test]
    fn a_camera_that_was_turned_is_not_strange_every_night() {
        let (day, night) = (scene(300, 1.0), scene(450, 1.0));
        let half = LEARN / 2;
        let mut memory = Memory::default();
        look(&mut memory, &scene(0, 1.0), 0, half);
        look(&mut memory, &scene(150, 1.0), 0, half);
        assert_eq!(look(&mut memory, &day, 3, SURE), Some(3));
        memory.accept(shape(&day));
        for _ in 0..3 {
            assert_eq!(look(&mut memory, &day, 0, half), None);
            assert_eq!(look(&mut memory, &night, 0, half), None);
        }
        // Then it is noticed again if it is covered.
        let covered = vec![12; SIZE.0 * SIZE.1];
        assert_eq!(look(&mut memory, &covered, 5, SURE), Some(5));
    }

    #[test]
    fn the_memory_is_limited_and_keeps_what_is_seen() {
        let usual = shape(&scene(0, 1.0));
        let mut memory = Memory::default();
        memory.look(usual.clone(), 0);
        for i in 1..100 {
            memory.look(shape(&scene(i * 41, 1.0)), 0);
            memory.look(usual.clone(), 0);
        }
        assert_eq!(memory.views.len(), MOST_VIEWS);
        assert_eq!(memory.views.last(), Some(&usual));
    }

    #[test]
    fn a_new_start_forgets_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let state = State {
            cameras: ["gate", "yard"]
                .map(|n| Arc::new(CameraState::new(n)))
                .into(),
            ..State::default()
        };
        let names = ["gate".to_owned()];
        let directory = dir.path().join("views");
        let mut watcher = Watcher::new(&directory, &state, &names);
        assert_eq!(watcher.0.len(), 1, "not every camera is watched");
        let raw = |data: Vec<u8>| Raw {
            width: SIZE.0,
            height: SIZE.1,
            colour: Colour::BT601,
            stretch: 1.0,
            data,
        };
        let (usual, covered) = (raw(scene(0, 1.0)), raw(vec![12; SIZE.0 * SIZE.1]));
        watcher.0[0].memory.looks = LEARN - 1;
        watcher.0[0].look(&usual, false, 1);
        for _ in 0..SURE {
            assert_eq!(state.cameras[0].get().unusual_ms, None);
            watcher.0[0].look(&covered, false, 5);
        }
        assert_eq!(state.cameras[0].get().unusual_ms, Some(5));

        state.cameras[0].update(|s| s.unusual_ms = None);
        let mut watcher = Watcher::new(&directory, &state, &names);
        assert_eq!(state.cameras[0].get().unusual_ms, Some(5));
        watcher.0[0].look(&covered, false, 6);
        assert_eq!(state.cameras[0].get().unusual_ms, Some(5));
        // Somebody wanted it so.
        watcher.0[0].look(&covered, true, 7);
        watcher.0[0].look(&covered, false, 8);
        assert_eq!(state.cameras[0].get().unusual_ms, None);

        std::fs::write(directory.join("gate.json"), "{\"views\": [\"AAAA\"]").unwrap();
        let watcher = Watcher::new(&directory, &state, &names);
        assert!(watcher.0[0].memory.views.is_empty());
    }
}
