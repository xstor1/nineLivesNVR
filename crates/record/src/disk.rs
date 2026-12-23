//! Keeps index and disk consistent and frees space.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use config::Storage;
use index::{Index, Segment};
use receive::now_ms;
use tracing::{error, info, warn};

use crate::shared::{Shared, lock};
use media::mp4;

/// Opens the index for writing. A damaged one is put aside and built again.
pub fn open_index(path: &Path) -> Result<Index> {
    match Index::open(path) {
        Err(e) if Index::is_corrupt(&e) => {
            error!("the index is damaged and will be rebuilt from the recordings: {e}");
            for suffix in ["", "-wal", "-shm"] {
                let from = PathBuf::from(format!("{}{suffix}", path.display()));
                let to = PathBuf::from(format!("{}.damaged{suffix}", path.display()));
                if from.exists() {
                    fs::rename(&from, &to).context("cannot put the damaged index aside")?;
                }
            }
            Ok(Index::open(path)?)
        }
        other => other.with_context(|| format!("cannot open {}", path.display())),
    }
}

fn entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut list = fs::read_dir(dir)?
        .map(|e| Ok(e?.path()))
        .collect::<io::Result<Vec<_>>>()?;
    list.sort();
    Ok(list)
}

/// Names of cameras that have recordings, including those no longer configured.
fn recorded_cameras(root: &Path) -> io::Result<Vec<String>> {
    Ok(entries(root)?
        .iter()
        .filter(|p| p.is_dir())
        .filter_map(|p| p.file_name()?.to_str())
        .filter(|n| config::valid_name(n))
        .map(str::to_owned)
        .collect())
}

/// Compares a file left behind by an earlier process with its content.
/// Returns `None`, and removes the file, if it holds no video.
fn recover(
    root: &Path,
    camera: &str,
    start_ms: i64,
    lost_packets: i64,
) -> io::Result<Option<Segment>> {
    let path = index::path(root, camera, start_ms);
    let file = match File::options().read(true).write(true).open(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let Some(c) = mp4::scan(&file)? else {
        warn!("removing {}, it holds no complete video", path.display());
        fs::remove_file(&path)?;
        return Ok(None);
    };
    if file.metadata()?.len() > c.bytes {
        file.set_len(c.bytes)?;
    }
    let number = |n: u64| i64::try_from(n).unwrap_or(0);
    Ok(Some(Segment {
        camera: camera.into(),
        start_ms,
        duration_ms: c.duration * 1000 / index::TICKS_PER_S,
        media_start: c.start,
        media_duration: c.duration,
        bytes: number(c.bytes),
        init_len: number(c.header),
        key: c.key,
        done: true,
        lost_packets,
        codec: c.codec,
        width: i64::from(c.width),
        height: i64::from(c.height),
    }))
}

/// Segments an earlier process may have left in a wrong state. Has to be called
/// before recording starts.
pub fn suspects(index: &Index, root: &Path) -> Result<Vec<Segment>> {
    let mut list = index.unfinished()?;
    for camera in recorded_cameras(root)? {
        // After a power failure even finished files may be incomplete.
        list.extend(index.latest(&camera, 6)?);
    }
    list.sort_by(|a, b| (&a.camera, a.start_ms).cmp(&(&b.camera, b.start_ms)));
    list.dedup_by(|a, b| (&a.camera, a.start_ms) == (&b.camera, b.start_ms));
    Ok(list)
}

/// Makes the index agree with the files. Runs while recording goes on.
pub fn reconcile(shared: &Shared, index: &mut Index, suspects: &[Segment]) -> Result<()> {
    let started = Instant::now();
    let (mut added, mut removed) = (0, 0);
    for s in suspects {
        match recover(&shared.root, &s.camera, s.start_ms, s.lost_packets)? {
            Some(found) if found != *s => index.save([&found])?,
            Some(_) => {}
            None => {
                index.remove(std::slice::from_ref(s))?;
                removed += 1;
            }
        }
    }
    for camera in recorded_cameras(&shared.root)? {
        // Rows without files, day by day to keep the lists short.
        let mut from = i64::MIN;
        loop {
            let rows = index.starting_between(&camera, from, i64::MAX, 5000)?;
            let Some(last) = rows.last() else { break };
            from = last.start_ms + 1;
            let mut gone = rows;
            gone.retain(|s| {
                let path = s.path(&shared.root);
                !shared.owns(&path) && !path.exists()
            });
            index.remove(&gone)?;
            removed += gone.len();
            if shared.stopping() {
                return Ok(());
            }
        }
        for day in entries(&shared.root.join(&camera))? {
            for hour in entries(&day).unwrap_or_default() {
                added += adopt(shared, index, &camera, &hour)?;
                if shared.stopping() {
                    return Ok(());
                }
            }
        }
    }
    info!(
        added,
        removed,
        "index compared with the disk in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Adds files of one directory that are missing in the index.
fn adopt(shared: &Shared, index: &mut Index, camera: &str, dir: &Path) -> Result<usize> {
    let mut files = Vec::new();
    for path in entries(dir).unwrap_or_default() {
        if let Some(start) = index::start_from_path(&path)
            && index::path(&shared.root, camera, start) == path
        {
            files.push((start, path));
        }
    }
    let (Some(first), Some(last)) = (
        files.iter().map(|f| f.0).min(),
        files.iter().map(|f| f.0).max(),
    ) else {
        return Ok(0);
    };
    // The order matters: a file is given up by its writer only after it is in
    // the index, so the index has to be read last.
    files.retain(|(_, path)| !shared.owns(path));
    let known: HashSet<i64> = index
        .starting_between(camera, first, last + 1, u32::MAX)?
        .iter()
        .map(|s| s.start_ms)
        .collect();
    let mut found = Vec::new();
    for (start, _) in files.iter().filter(|(start, _)| !known.contains(start)) {
        found.extend(recover(&shared.root, camera, *start, 0)?);
    }
    index.save(&found)?;
    Ok(found.len())
}

const GB: f64 = 1e9;

pub fn free_bytes(root: &Path) -> io::Result<u64> {
    let s = rustix::fs::statvfs(root)?;
    Ok(s.f_bavail * s.f_frsize)
}

/// Deletes recordings that are too old or take too much space.
pub struct Retention {
    shared: Arc<Shared>,
    storage: Storage,
    index_path: PathBuf,
}

impl Retention {
    pub fn new(shared: Arc<Shared>, storage: Storage) -> Self {
        Self {
            index_path: storage.recorder_db(),
            shared,
            storage,
        }
    }

    pub fn run(self) {
        let mut full_check = Instant::now();
        let mut first = true;
        while !self.shared.stopping() {
            let full = first || full_check.elapsed() >= Duration::from_secs(60);
            let result = Index::open(&self.index_path)
                .map_err(anyhow::Error::from)
                .and_then(|mut index| {
                    if full {
                        full_check = Instant::now();
                        self.by_age(&mut index, now_ms())?;
                        self.by_size(&mut index)?;
                    }
                    self.by_free_space(&mut index, || Ok(free_bytes(&self.shared.root)?))
                });
            first = false;
            let error = match result {
                Ok(None) => None,
                Ok(Some(problem)) => Some(problem),
                Err(e) => Some(format!("cannot free space: {e:#}")),
            };
            let mut shown = lock(&self.shared.disk_error);
            if let Some(e) = &error
                && *shown != error
            {
                error!("{e}");
            }
            *shown = error;
            drop(shown);
            self.shared.need_space.wait(Duration::from_secs(5));
        }
    }

    fn delete(&self, index: &mut Index, segments: &[Segment]) -> Result<()> {
        self.shared.check_disk()?;
        for s in segments {
            let path = s.path(&self.shared.root);
            match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    return Err(e).with_context(|| format!("cannot delete {}", path.display()));
                }
                _ => {}
            }
            // Both fail, as they should, while something is left inside.
            for dir in path.ancestors().skip(1).take(2) {
                if fs::remove_dir(dir).is_err() {
                    break;
                }
            }
        }
        index.remove(segments)?;
        Ok(())
    }

    pub fn by_age(&self, index: &mut Index, now: i64) -> Result<()> {
        for name in recorded_cameras(&self.shared.root)? {
            let own = lock(&self.shared.keep_days).get(&name).copied();
            let days = own.or(self.storage.keep_days);
            let Some(days) = days else { continue };
            let before = now - (days * 86_400_000.0) as i64;
            loop {
                let mut old = index.oldest(Some(&name), Some(before), 500)?;
                old.retain(|s| s.end_ms() <= before);
                if old.is_empty() || self.shared.stopping() {
                    break;
                }
                self.delete(index, &old)?;
            }
        }
        Ok(())
    }

    pub fn by_size(&self, index: &mut Index) -> Result<()> {
        let Some(max) = self.storage.max_gb else {
            return Ok(());
        };
        let mut excess = index.total_bytes()? - (max * GB) as i64;
        while excess > 0 && !self.shared.stopping() {
            let mut old = index.oldest(None, None, 100)?;
            let mut freed = 0;
            old.retain(|s| {
                let needed = freed < excess;
                freed += if needed { s.bytes } else { 0 };
                needed
            });
            if old.is_empty() {
                break;
            }
            self.delete(index, &old)?;
            excess -= freed;
        }
        Ok(())
    }

    /// Returns a description of the problem if there is nothing left to delete.
    pub fn by_free_space(
        &self,
        index: &mut Index,
        free: impl Fn() -> Result<u64>,
    ) -> Result<Option<String>> {
        let wanted = (self.storage.min_free_gb * GB) as u64;
        let mut deleted = 0;
        while free()? < wanted {
            if self.shared.stopping() {
                return Ok(None);
            }
            let old = index.oldest(None, None, 20)?;
            if old.is_empty() {
                return Ok(Some(format!(
                    "only {:.1} GB free on the recording disk and there are no recordings left to delete",
                    free()? as f64 / GB
                )));
            }
            self.delete(index, &old)?;
            deleted += old.len();
        }
        if deleted > 0 {
            info!("deleted {deleted} oldest segments to free space");
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::tests::info;
    use config::Config;
    use media::mp4::{Sample, fragment, header};
    use std::cell::Cell;

    const T0: i64 = 1_700_000_000_000;

    struct Fixture {
        dir: tempfile::TempDir,
        shared: Arc<Shared>,
        index: Index,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("rec");
            fs::create_dir(&root).unwrap();
            Self {
                shared: Arc::new(Shared::new(&root, Vec::new()).unwrap()),
                index: Index::open(&dir.path().join("recorder.db")).unwrap(),
                dir,
            }
        }
        fn file(&self, camera: &str, start_ms: i64, tail: &[u8]) -> PathBuf {
            let path = index::path(&self.shared.root, camera, start_ms);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let sample = Sample {
                duration: 900_000,
                offset: 0,
                key: true,
                data: vec![1; 1000],
            };
            let data = [header(&info()), fragment(1, 0, &[sample]), tail.to_vec()].concat();
            fs::write(&path, data).unwrap();
            path
        }
        fn retention(&self, storage: &str) -> Retention {
            let text = format!(
                "[storage]\nrecordings='/r'\ndata='/d'\n{storage}\n\
                 [[camera]]\nname='a'\nmain='rtsp://h/'\n\
                 [[camera]]\nname='b'\nmain='rtsp://h/'\nkeep_days=10"
            );
            let config = Config::parse(&text, |_| None).unwrap();
            let days = config.cameras.iter();
            let days = days.filter_map(|c| Some((c.name.clone(), c.keep_days?)));
            *lock(&self.shared.keep_days) = days.collect();
            Retention::new(self.shared.clone(), config.storage)
        }
        fn starts(&self, camera: &str) -> Vec<i64> {
            let rows = self
                .index
                .starting_between(camera, 0, i64::MAX, 100)
                .unwrap();
            rows.iter().map(|s| (s.start_ms - T0) / 1000).collect()
        }
    }

    #[test]
    fn index_is_rebuilt_from_files() {
        let mut f = Fixture::new();
        f.file("a", T0, b"");
        let cut = f.file("a", T0 + 10_000, b"\0\0\x10\0moof half written");
        fs::write(f.shared.root.join("notes.txt"), "x").unwrap();
        fs::write(cut.with_file_name("other.mp4"), "x").unwrap();
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        assert_eq!(f.starts("a"), [0, 10]);
        let s = f.index.get("a", T0 + 10_000).unwrap().unwrap();
        assert_eq!(
            (s.duration_ms, s.done, s.codec.as_str()),
            (10_000, true, "avc1.640033")
        );
        assert_eq!(fs::metadata(&cut).unwrap().len(), s.bytes as u64);
    }

    #[test]
    fn after_a_crash_unfinished_segments_match_their_files() {
        let mut f = Fixture::new();
        f.file("a", T0, b"");
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let good = f.index.get("a", T0).unwrap().unwrap();
        // The index is behind for one segment and ahead for two others.
        let row = |start_ms| Segment {
            start_ms,
            done: false,
            bytes: 5,
            lost_packets: 3,
            ..good.clone()
        };
        f.index
            .save([&row(T0), &row(T0 + 10_000), &row(T0 + 20_000)])
            .unwrap();
        let empty = f.file("a", T0 + 10_000, b"");
        fs::write(&empty, header(&info())).unwrap();
        let list = suspects(&f.index, &f.shared.root).unwrap();
        reconcile(&f.shared, &mut f.index, &list).unwrap();
        let expected = Segment {
            lost_packets: 3,
            ..good
        };
        assert_eq!(f.index.get("a", T0).unwrap(), Some(expected));
        assert_eq!(f.starts("a"), [0]);
        assert!(!empty.exists());
    }

    #[test]
    fn files_being_written_are_left_alone() {
        let mut f = Fixture::new();
        let path = f.file("a", T0, b"half");
        let len = fs::metadata(&path).unwrap().len();
        f.shared.own(path.clone());
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        assert_eq!(f.starts("a"), [0i64; 0]);
        assert_eq!(fs::metadata(&path).unwrap().len(), len);
    }

    #[test]
    fn a_damaged_index_is_put_aside() {
        let f = Fixture::new();
        let path = f.dir.path().join("broken.db");
        fs::write(&path, vec![0x55; 8192]).unwrap();
        assert_eq!(open_index(&path).unwrap().total_bytes().unwrap(), 0);
        assert!(f.dir.path().join("broken.db.damaged").exists());
    }

    #[test]
    fn age_limit_can_differ_between_cameras() {
        let mut f = Fixture::new();
        let day = 86_400_000;
        for camera in ["a", "b", "removed"] {
            for d in [0, 5, 20] {
                f.file(camera, T0 - d * day, b"");
            }
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let r = f.retention("keep_days=1");
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        assert_eq!(f.starts("a"), [0]);
        assert_eq!(f.starts("b"), [-5 * 86_400, 0]);
        assert_eq!(f.starts("removed"), [0]);
        assert_eq!(
            entries(&f.shared.root.join("a")).unwrap().len(),
            1,
            "empty days are removed"
        );
    }

    #[test]
    fn oldest_recordings_of_all_cameras_go_first() {
        let mut f = Fixture::new();
        for (camera, s) in [("a", 0), ("b", 5), ("a", 10), ("b", 15)] {
            f.file(camera, T0 + s * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let one = f.index.total_bytes().unwrap() / 4;
        let r = f.retention(&format!("max_gb={}", (2 * one) as f64 / GB));
        r.by_size(&mut f.index).unwrap();
        assert_eq!((f.starts("a"), f.starts("b")), (vec![10], vec![15]));
        assert!(!index::path(&f.shared.root, "a", T0).exists());
    }

    #[test]
    fn space_is_freed_until_the_limit_and_failure_is_reported() {
        let mut f = Fixture::new();
        for s in 0..30 {
            f.file("a", T0 + s * 10_000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let r = f.retention("min_free_gb=1");
        let checks = Cell::new(0);
        let recovers = || {
            checks.set(checks.get() + 1);
            Ok(if checks.get() > 1 { 2_000_000_000 } else { 0 })
        };
        assert_eq!(r.by_free_space(&mut f.index, recovers).unwrap(), None);
        assert_eq!(f.starts("a").len(), 10);
        let problem = r.by_free_space(&mut f.index, || Ok(0)).unwrap();
        assert!(problem.unwrap().contains("no recordings left"));
        assert_eq!(f.starts("a").len(), 0);
    }
}
