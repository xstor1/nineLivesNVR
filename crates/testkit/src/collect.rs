//! Reads recordings of `nvr record` while they are being made.
//!
//! In a long test old recordings are deleted to stay within the disk limit, and
//! reading everything back at the end would take hours.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::config::Codec;
use crate::gaps::RecordedFrame;
use crate::recordings::{Segment, read};

const EVERY: Duration = Duration::from_secs(10);
const ATTEMPTS: u32 = 3;
const JOBS: usize = 4;

/// What was found of one camera so far, in the order it was written.
#[derive(Default)]
pub struct Collected {
    pub frames: Vec<RecordedFrame>,
    pub segments: usize,
    pub unreadable: u64,
    seen: HashSet<PathBuf>,
    failed: BTreeMap<PathBuf, u32>,
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.path()).collect()
}

/// `DAY/HOUR/START_MS.mp4` below the directory of a camera.
fn files(camera: &Path) -> impl Iterator<Item = (PathBuf, i64)> {
    let hours = list(camera).into_iter().flat_map(|day| list(&day));
    hours.flat_map(|hour| list(&hour)).filter_map(|path| {
        let start = path.file_name()?.to_str()?.strip_suffix(".mp4")?;
        let start = start.parse().ok()?;
        Some((path, start))
    })
}

impl Collected {
    /// Files not read yet, oldest first. The last one is still being written
    /// unless the recorder has ended.
    fn new_files(&self, camera: &Path, ended: bool) -> Vec<(PathBuf, i64)> {
        let mut found: Vec<(SystemTime, i64, PathBuf)> = files(camera)
            .filter(|(path, _)| !self.seen.contains(path))
            .filter_map(|(path, start)| {
                // The time of writing, because the recorder's clock may jump.
                let written = fs::metadata(&path).ok()?.modified().ok()?;
                Some((written, start, path))
            })
            .collect();
        found.sort();
        if !ended {
            found.pop();
        }
        found.into_iter().map(|(_, s, p)| (p, s)).collect()
    }

    fn round(&mut self, camera: &Path, codec: Codec, ended: bool) {
        for (path, start_ms) in self.new_files(camera, ended) {
            let segment = Segment {
                path: path.clone(),
                start: start_ms as f64 / 1000.0,
            };
            let (frames, unreadable) = read(&[segment], codec);
            if unreadable > 0 {
                let attempts = self.failed.entry(path.clone()).or_default();
                *attempts += 1;
                if *attempts < ATTEMPTS && !ended {
                    // Later files wait too, to keep the order.
                    return;
                }
                self.unreadable += 1;
            }
            self.frames.extend(frames);
            self.segments += 1;
            self.seen.insert(path);
        }
    }
}

/// Collects until `ended` is set, then reads the rest.
pub fn collect(
    root: &Path,
    cameras: &[(String, Codec)],
    ended: &AtomicBool,
) -> BTreeMap<String, Collected> {
    let mut all: Vec<_> = cameras.iter().map(|_| Collected::default()).collect();
    loop {
        let last = ended.load(Ordering::SeqCst);
        let mut work: Vec<_> = cameras.iter().zip(&mut all).collect();
        let share = work.len().div_ceil(JOBS).max(1);
        std::thread::scope(|scope| {
            for chunk in work.chunks_mut(share) {
                scope.spawn(move || {
                    for ((name, codec), collected) in chunk {
                        collected.round(&root.join(name), *codec, last);
                    }
                });
            }
        });
        if last {
            break;
        }
        let pause = std::time::Instant::now();
        while pause.elapsed() < EVERY && !ended.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    cameras.iter().map(|c| c.0.clone()).zip(all).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_read_in_the_order_they_were_written() {
        let dir = std::env::temp_dir().join(format!("testkit-collect-{}", std::process::id()));
        let mut time = SystemTime::now() - Duration::from_secs(100);
        for name in [
            "d/01/3000.mp4",
            "d/01/9000.mp4",
            "d/00/2000.mp4",
            "d/01/4000.mp4",
            "d/01/x",
        ] {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let file = fs::File::create(&path).unwrap();
            file.set_modified(time).unwrap();
            time += Duration::from_secs(1);
        }
        let mut c = Collected::default();
        let starts = |c: &Collected, ended| -> Vec<i64> {
            c.new_files(&dir, ended).into_iter().map(|f| f.1).collect()
        };
        assert_eq!(starts(&c, false), [3000, 9000, 2000]);
        c.seen.insert(dir.join("d/01/9000.mp4"));
        assert_eq!(starts(&c, true), [3000, 2000, 4000]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
