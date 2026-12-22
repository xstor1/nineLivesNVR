//! Reads recordings of `nvr record` while they are being made.
//!
//! In a long test old recordings are deleted to stay within the disk limit, and
//! reading everything back at the end would take hours.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::ops::Range;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::config::Codec;
use crate::gaps::RecordedFrame;
use crate::recordings::{Segment, read};

const EVERY: Duration = Duration::from_secs(10);
const ATTEMPTS: u32 = 3;
const JOBS: usize = 4;

/// Stays the same when the recorder corrects the time in the name of a file.
type Identity = (u64, SystemTime);

struct Found {
    path: PathBuf,
    start_ms: i64,
    identity: Identity,
}

/// What was found of one camera so far, in the order it was written.
#[derive(Default)]
pub struct Collected {
    pub frames: Vec<RecordedFrame>,
    pub segments: usize,
    pub unreadable: u64,
    /// Start and frames of the files read so far.
    seen: HashMap<Identity, (i64, Range<usize>)>,
    failed: HashMap<Identity, u32>,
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
    fn new_files(&mut self, camera: &Path, ended: bool) -> Vec<Found> {
        let mut found = Vec::new();
        for (path, start_ms) in files(camera) {
            let Ok(data) = fs::metadata(&path) else {
                continue;
            };
            let Ok(written) = data.modified() else {
                continue;
            };
            let identity = (data.ino(), written);
            if let Some((known_ms, frames)) = self.seen.get_mut(&identity) {
                let moved = (start_ms - *known_ms) as f64 / 1000.0;
                *known_ms = start_ms;
                for frame in &mut self.frames[frames.clone()] {
                    frame.time += moved;
                }
                continue;
            }
            found.push(Found {
                path,
                start_ms,
                identity,
            });
        }
        // By the time of writing, because the recorder's clock may jump.
        found.sort_by_key(|f| (f.identity.1, f.start_ms));
        if !ended {
            found.pop();
        }
        found
    }

    fn round(&mut self, camera: &Path, codec: Codec, ended: bool) {
        for found in self.new_files(camera, ended) {
            let segment = Segment {
                path: found.path,
                start: found.start_ms as f64 / 1000.0,
            };
            let (frames, unreadable) = read(&[segment], codec);
            if unreadable > 0 {
                let attempts = self.failed.entry(found.identity).or_default();
                *attempts += 1;
                if *attempts < ATTEMPTS && !ended {
                    // Later files wait too, to keep the order.
                    return;
                }
                self.unreadable += 1;
            }
            let first = self.frames.len();
            self.frames.extend(frames);
            self.segments += 1;
            let frames = first..self.frames.len();
            self.seen.insert(found.identity, (found.start_ms, frames));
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
        let starts = |c: &mut Collected, ended| -> Vec<i64> {
            let found = c.new_files(&dir, ended);
            found.into_iter().map(|f| f.start_ms).collect()
        };
        assert_eq!(starts(&mut c, false), [3000, 9000, 2000]);
        let read = c.new_files(&dir, false).remove(1);
        c.seen.insert(read.identity, (9000, 0..1));
        c.frames = vec![RecordedFrame { time: 9.0, hash: 0 }];
        assert_eq!(starts(&mut c, true), [3000, 2000, 4000]);
        // The recorder found out that the video had been held up.
        fs::rename(read.path, dir.join("d/00/5000.mp4")).unwrap();
        assert_eq!(starts(&mut c, true), [3000, 2000, 4000]);
        assert_eq!(c.frames[0].time, 5.0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
