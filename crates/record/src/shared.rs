//! State shared by the threads of the recorder.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use index::{CameraStatus, Segment, State};
use receive::now_ms;

use crate::rules::Rules;

/// Each one keeps a file open.
const MOST_CLOSED: usize = 256;

/// So many files wait for an index that cannot be written, some hours of many
/// cameras. The memory of the computer has to last for weeks.
const MOST_CHANGES: usize = 50_000;

/// What has to be done in the index.
#[derive(Default)]
pub struct Changes {
    pub saved: Vec<Segment>,
    /// These have got another start time and are no longer known by this one.
    pub gone: Vec<Segment>,
}

#[cfg(test)]
impl Shared {
    /// With the settings that count when nothing is set.
    pub fn plain(root: &Path) -> Self {
        let text = "[storage]\nrecordings='/r'\ndata='/d'";
        let config = config::Config::parse(text, |_| None).unwrap();
        Self::new(root, Rules::new(&config)).unwrap()
    }
}

/// A panic elsewhere must not spread: all guarded data stays usable.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets a thread sleep until something happens or time is up.
#[derive(Default)]
pub struct Signal {
    raised: Mutex<bool>,
    changed: Condvar,
}

impl Signal {
    pub fn raise(&self) {
        *lock(&self.raised) = true;
        self.changed.notify_all();
    }
    pub fn wait(&self, time: Duration) {
        let raised = lock(&self.raised);
        let mut raised = self
            .changed
            .wait_timeout_while(raised, time, |r| !*r)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
        *raised = false;
    }
}

pub struct CameraState {
    pub name: String,
    status: Mutex<CameraStatus>,
    /// The fullest its buffer was since somebody asked.
    fullest: Mutex<f64>,
}

impl CameraState {
    pub fn new(name: &str) -> Self {
        let status = CameraStatus {
            since_ms: now_ms(),
            ..CameraStatus::default()
        };
        Self {
            name: name.into(),
            status: Mutex::new(status),
            fullest: Mutex::default(),
        }
    }
    /// Such a share of the buffer waits for the disk.
    pub fn waits(&self, share: f64) {
        let mut fullest = lock(&self.fullest);
        *fullest = fullest.max(share);
        drop(fullest);
        self.update(|s| {
            if share > s.fullest {
                (s.fullest, s.fullest_ms) = (share, now_ms());
            }
        });
    }
    pub fn take_fullest(&self) -> f64 {
        std::mem::take(&mut lock(&self.fullest))
    }
    pub fn update(&self, change: impl FnOnce(&mut CameraStatus)) {
        change(&mut lock(&self.status));
    }
    pub fn enter(&self, state: State) {
        self.update(|s| {
            if s.state != state {
                s.state = state;
                s.since_ms = now_ms();
            }
        });
    }
    pub fn get(&self) -> CameraStatus {
        lock(&self.status).clone()
    }
}

pub struct Shared {
    pub root: PathBuf,
    device: u64,
    /// Changes of segments not yet in the index, by identity. Repeated changes
    /// of one segment replace each other, so this grows only by new files while
    /// the index cannot be written.
    /// `false` marks an identity that no longer exists.
    changes: Mutex<BTreeMap<(String, i64), (Segment, bool)>>,
    /// Some changes were too many to be remembered.
    forgotten: AtomicBool,
    /// Files made by this process that are not yet finished in the index.
    /// The comparison of index and disk must leave them alone.
    owned: Mutex<HashSet<PathBuf>>,
    /// The file each camera is writing, to be synced regularly.
    pub open_files: Mutex<HashMap<String, Arc<File>>>,
    /// Finished files whose last seconds were not synced yet.
    closed_files: Mutex<Vec<Arc<File>>>,
    /// Those that are being recorded; they can change at any time.
    pub cameras: Mutex<Vec<Arc<CameraState>>>,
    /// What to keep and for how long. Can change at any time.
    pub rules: Mutex<Arc<Rules>>,
    /// Problem with the disk or the index that concerns all cameras.
    pub disk_error: Mutex<Option<String>>,
    pub index_error: Mutex<Option<String>>,
    /// Why what is recorded is not what the settings say.
    pub settings_error: Mutex<Option<String>>,
    /// Since when nothing at all could be written.
    unwritten_since: Mutex<Option<Instant>>,
    /// Somebody found damage in the index.
    index_damaged: AtomicBool,
    /// The number of the last comparison with the disk, and until when the index
    /// has everything. It has all there is, unless it is being filled.
    complete: Mutex<(u64, i64)>,
    /// Asks retention to look for space at once.
    pub need_space: Signal,
    stop: AtomicBool,
    index_may_finish: AtomicBool,
}

impl Shared {
    pub fn new(root: &Path, rules: Rules) -> io::Result<Self> {
        Ok(Self {
            root: root.to_owned(),
            device: std::fs::metadata(root)?.dev(),
            changes: Mutex::default(),
            forgotten: AtomicBool::new(false),
            owned: Mutex::default(),
            open_files: Mutex::default(),
            closed_files: Mutex::default(),
            cameras: Mutex::default(),
            rules: Mutex::new(Arc::new(rules)),
            disk_error: Mutex::default(),
            index_error: Mutex::default(),
            settings_error: Mutex::default(),
            unwritten_since: Mutex::default(),
            index_damaged: AtomicBool::new(false),
            complete: Mutex::new((0, i64::MAX)),
            need_space: Signal::default(),
            stop: AtomicBool::new(false),
            index_may_finish: AtomicBool::new(false),
        })
    }

    /// After a disk drops out, its mount point is an empty directory of another
    /// disk. Recording there would fill the system disk.
    pub fn check_disk(&self) -> io::Result<()> {
        if std::fs::metadata(&self.root)?.dev() == self.device {
            Ok(())
        } else {
            Err(io::Error::other("the recording disk is not mounted"))
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.need_space.raise();
    }
    /// The index is empty and has to be filled from the disk. Until then nobody
    /// knows what is the oldest. Returns the number of this comparison.
    pub fn compare_anew(&self) -> u64 {
        let mut complete = lock(&self.complete);
        *complete = (complete.0 + 1, i64::MIN);
        complete.0
    }
    /// The number of the comparison that counts.
    pub fn comparison(&self) -> u64 {
        lock(&self.complete).0
    }
    pub fn compared_until(&self, comparison: u64, ms: i64) {
        let mut complete = lock(&self.complete);
        // An older one may still look at an index that was replaced since then.
        if complete.0 == comparison {
            // If the index was complete before, this changes nothing.
            complete.1 = complete.1.max(ms);
        }
    }
    pub fn compared(&self, comparison: u64) {
        self.compared_until(comparison, i64::MAX);
    }
    pub fn complete_until_ms(&self) -> i64 {
        lock(&self.complete).1
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Whether a camera could just write its video.
    pub fn wrote(&self, worked: bool) {
        let mut since = lock(&self.unwritten_since);
        if worked {
            *since = None;
        } else {
            since.get_or_insert_with(Instant::now);
        }
    }
    /// For how long no camera could write anything although some tried.
    pub fn unwritten(&self) -> Option<Duration> {
        lock(&self.unwritten_since).map(|t| t.elapsed())
    }

    pub fn report_index(&self, error: &anyhow::Error) {
        if crate::disk::is_damage(error) {
            self.index_damaged.store(true, Ordering::SeqCst);
        }
    }
    pub fn index_was_damaged(&self) -> bool {
        self.index_damaged.swap(false, Ordering::SeqCst)
    }

    /// All writers are done, the index needs only one more commit.
    pub fn finish_index(&self) {
        self.index_may_finish.store(true, Ordering::SeqCst);
    }
    pub fn index_may_finish(&self) -> bool {
        self.index_may_finish.load(Ordering::SeqCst)
    }

    /// Files that may hold video that is not on the disk yet.
    pub fn to_sync(&self) -> Vec<Arc<File>> {
        let mut files = std::mem::take(&mut *lock(&self.closed_files));
        files.extend(lock(&self.open_files).values().cloned());
        files
    }
    /// Has what was written last synced once more. The kernel alone may take half
    /// a minute, and a power failure would take all of that.
    pub fn closed(&self, file: Arc<File>) {
        let mut files = lock(&self.closed_files);
        // If the disk is too slow for this, the kernel has to do it.
        if files.len() < MOST_CLOSED {
            files.push(file);
        }
    }

    pub fn own(&self, path: PathBuf) {
        lock(&self.owned).insert(path);
    }
    pub fn owns(&self, path: &Path) -> bool {
        lock(&self.owned).contains(path)
    }
    pub fn disown(&self, path: &Path) {
        lock(&self.owned).remove(path);
    }

    pub fn change(&self, segment: Segment) {
        let key = (segment.camera.clone(), segment.start_ms);
        lock(&self.changes).insert(key, (segment, true));
    }
    /// The file was deleted although the index may still get it.
    pub fn deleted(&self, segment: Segment) {
        let key = (segment.camera.clone(), segment.start_ms);
        lock(&self.changes).insert(key, (segment, false));
    }
    /// Whether this may still be written. Finished ones wait for the index only.
    pub fn may_grow(&self, segment: &Segment) -> bool {
        let key = (segment.camera.clone(), segment.start_ms);
        let finished = lock(&self.changes).get(&key).is_some_and(|(s, _)| s.done);
        !finished && self.owns(&segment.path(&self.root))
    }
    /// The same segment under another start time.
    pub fn replace(&self, old: Segment, new: Segment) {
        let mut changes = lock(&self.changes);
        changes.insert((old.camera.clone(), old.start_ms), (old, false));
        changes.insert((new.camera.clone(), new.start_ms), (new, true));
    }
    pub fn take_changes(&self) -> Changes {
        let mut result = Changes::default();
        for (segment, exists) in std::mem::take(&mut *lock(&self.changes)).into_values() {
            if exists {
                result.saved.push(segment);
            } else {
                result.gone.push(segment);
            }
        }
        result
    }
    /// Forgets what is finished if too much waits for the index. Comparing it with
    /// the disk finds that again.
    pub fn limit_changes(&self) {
        let mut changes = lock(&self.changes);
        if changes.len() <= MOST_CHANGES {
            return;
        }
        // First, so that no commit in between takes the index for complete.
        self.forgotten.store(true, Ordering::SeqCst);
        changes.retain(|_, (segment, exists)| {
            let keeps = *exists && !segment.done;
            if !keeps {
                self.disown(&segment.path(&self.root));
            }
            keeps
        });
    }
    /// Whether something was forgotten since the last call.
    pub fn has_forgotten(&self) -> bool {
        self.forgotten.swap(false, Ordering::SeqCst)
    }
    /// Puts changes back that could not be saved, unless newer ones exist.
    pub fn return_changes(&self, returned: Changes) {
        let mut changes = lock(&self.changes);
        let saved = returned.saved.into_iter().map(|s| (s, true));
        for (s, exists) in saved.chain(returned.gone.into_iter().map(|s| (s, false))) {
            changes
                .entry((s.camera.clone(), s.start_ms))
                .or_insert((s, exists));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_for_the_index_has_a_limit() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::plain(dir.path());
        let segment = |start_ms, done| Segment {
            camera: "a".into(),
            start_ms,
            done,
            ..Segment::default()
        };
        let add = |segment: Segment| {
            shared.own(segment.path(dir.path()));
            shared.change(segment);
        };
        add(segment(0, true));
        shared.limit_changes();
        assert!(!shared.has_forgotten());
        for i in 1..=MOST_CHANGES as i64 {
            add(segment(i, true));
        }
        add(segment(-1, false));
        shared.limit_changes();
        // What is being written comes again anyway, the rest is on the disk.
        assert_eq!(shared.take_changes().saved, [segment(-1, false)]);
        assert!(shared.has_forgotten() && !shared.has_forgotten());
        assert!(!shared.owns(&segment(1, true).path(dir.path())));
        assert!(shared.owns(&segment(-1, false).path(dir.path())));
    }
}
