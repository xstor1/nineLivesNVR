//! Keeps index and disk consistent and frees space.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use events::{Bookmarks, Events, Known};
use index::{Index, Segment};
use receive::now_ms;
use tracing::{error, info, warn};

use crate::rules::Rules;
use crate::shared::{Shared, lock};
use media::mp4;

/// Whether the index is damaged, not just unavailable.
pub fn is_damage(error: &anyhow::Error) -> bool {
    let mut causes = error.chain();
    causes.any(|e| e.downcast_ref().is_some_and(Index::is_corrupt))
}

/// Opens the index for writing and finds what an earlier process left behind. A
/// damaged one is put aside and built again.
pub fn open_index(path: &Path, root: &Path) -> Result<(Index, Vec<Segment>)> {
    let open = || {
        let index = Index::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let found = suspects(&index, root)?;
        Ok((index, found))
    };
    match open() {
        Err(e) if is_damage(&e) => {
            error!("the index is damaged and will be rebuilt from the recordings: {e:#}");
            put_aside(path)?;
            open()
        }
        other => other,
    }
}

/// Makes room for a new index. Whoever still has the old one open keeps it.
pub fn put_aside(path: &Path) -> Result<()> {
    index::put_aside(path).context("cannot put the damaged index aside")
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
    known: Option<&Segment>,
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
        // The file does not tell.
        lost_packets: known.map_or(0, |s| s.lost_packets),
        damage: known.and_then(|s| s.damage),
        codec: c.codec,
        width: i64::from(c.width),
        height: i64::from(c.height),
    }))
}

/// Segments an earlier process may have left in a wrong state. Has to be called
/// before recording starts.
fn suspects(index: &Index, root: &Path) -> Result<Vec<Segment>> {
    let mut list = index.unfinished()?;
    for camera in recorded_cameras(root)? {
        // After a power failure even finished files may be incomplete.
        list.extend(index.latest(&camera, 6)?);
    }
    list.sort_by(|a, b| (&a.camera, a.start_ms).cmp(&(&b.camera, b.start_ms)));
    list.dedup_by(|a, b| (&a.camera, a.start_ms) == (&b.camera, b.start_ms));
    Ok(list)
}

/// When the last recording ended before the start. If the clock ran ahead once,
/// some are from the future, and they say nothing about the time that is now.
pub fn newest_before(index: &Index, now: i64) -> index::Result<Option<i64>> {
    let last = index.latest_end_before(now)?;
    if last.is_some_and(|end| now - end < DAY_MS) {
        return Ok(last);
    }
    index.latest_end_before(i64::MAX)
}

/// The directories of these cameras, one for each hour, the oldest first. Counts
/// what cannot be read.
fn hours(root: &Path, cameras: &[String], unread: &mut usize) -> Vec<(Hour, String, PathBuf)> {
    let mut list = |dir: &Path| {
        entries(dir).unwrap_or_else(|e| {
            // Files that do not belong here are nobody's business.
            if dir.is_dir() {
                warn!("cannot read {}: {e}", dir.display());
                *unread += 1;
            }
            Vec::new()
        })
    };
    let mut hours = Vec::new();
    for camera in cameras {
        for day in list(&root.join(camera)) {
            for dir in list(&day) {
                let hour = day.file_name().zip(dir.file_name());
                let hour = hour.map(|(d, h)| (d.to_owned(), h.to_owned()));
                hours.push((hour, camera.clone(), dir));
            }
        }
    }
    hours.sort();
    hours
}

/// Day and hour, as the directories are called.
type Hour = Option<(OsString, OsString)>;

/// Makes the index agree with the files. Runs while recording goes on. Returns
/// how many files or directories could not be read.
pub fn reconcile(
    shared: &Shared,
    comparison: u64,
    index: &mut Index,
    suspects: &[Segment],
) -> Result<usize> {
    let started = Instant::now();
    let (mut added, mut removed, mut unread) = (0, 0, 0);
    for s in suspects {
        // One bad place on the disk must not hide everything else.
        let found = match recover(&shared.root, &s.camera, s.start_ms, Some(s)) {
            Ok(found) => found,
            Err(e) => {
                warn!("cannot read {}: {e}", s.path(&shared.root).display());
                unread += 1;
                continue;
            }
        };
        match found {
            Some(found) if found != *s => index.save([&found])?,
            Some(_) => {}
            None => {
                shared.check_disk()?;
                index.remove(std::slice::from_ref(s))?;
                removed += 1;
            }
        }
    }
    let cameras = recorded_cameras(&shared.root)?;
    // On a new disk there is nothing yet, not even their directories.
    let mut known = index.cameras()?;
    known.retain(|c| !cameras.contains(c));
    for camera in cameras.iter().chain(&known) {
        // Rows without files, day by day to keep the lists short.
        let mut from = i64::MIN;
        loop {
            let rows = index.starting_between(camera, from, i64::MAX, 5000)?;
            let Some(last) = rows.last() else { break };
            from = last.start_ms + 1;
            let mut gone = rows;
            gone.retain(|s| {
                let path = s.path(&shared.root);
                !shared.owns(&path) && matches!(path.try_exists(), Ok(false))
            });
            // Without the disk no file exists.
            shared.check_disk()?;
            index.remove(&gone)?;
            removed += gone.len();
            if shared.stopping() {
                return Ok(0);
            }
        }
    }
    // The oldest of all cameras first, because they are the first to go if there is
    // no space, and then nobody may take new ones for them.
    let (mut last_hour, mut latest_ms) = (None, i64::MIN);
    for (hour, camera, dir) in hours(&shared.root, &cameras, &mut unread) {
        if last_hour.as_ref() != Some(&hour) {
            shared.compared_until(comparison, latest_ms);
            last_hour = Some(hour);
        }
        let found = adopt(shared, index, &camera, &dir)?;
        added += found.added;
        unread += found.unread;
        latest_ms = latest_ms.max(found.latest_ms);
        if shared.stopping() {
            return Ok(0);
        }
    }
    info!(
        added,
        removed,
        "index compared with the disk in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    Ok(unread)
}

/// What was in one directory.
struct Adopted {
    added: usize,
    unread: usize,
    /// When its last file begins.
    latest_ms: i64,
}

/// Adds files of one directory that are missing in the index.
fn adopt(shared: &Shared, index: &mut Index, camera: &str, dir: &Path) -> Result<Adopted> {
    let mut unread = 0;
    let mut bad = |path: &Path, e: &io::Error| {
        warn!("cannot read {}: {e}", path.display());
        unread += 1;
    };
    let mut files = Vec::new();
    let inside = match entries(dir) {
        Ok(inside) => inside,
        Err(e) if dir.is_dir() => {
            bad(dir, &e);
            Vec::new()
        }
        Err(_) => Vec::new(),
    };
    for path in inside {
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
        return Ok(Adopted {
            added: 0,
            unread,
            latest_ms: i64::MIN,
        });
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
    for (start, path) in files.iter().filter(|(start, _)| !known.contains(start)) {
        match recover(&shared.root, camera, *start, None) {
            Ok(segment) => found.extend(segment),
            Err(e) => bad(path, &e),
        }
    }
    index.save(&found)?;
    Ok(Adopted {
        added: found.len(),
        unread,
        latest_ms: last,
    })
}

const GB: f64 = 1e9;
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy)]
pub struct Space {
    pub free: u64,
    pub all: u64,
}

pub fn space(root: &Path) -> io::Result<Space> {
    let s = rustix::fs::statvfs(root)?;
    Ok(Space {
        free: s.f_bavail * s.f_frsize,
        all: s.f_blocks * s.f_frsize,
    })
}

/// So much is always left of what nothing protects, or a full disk would hold
/// old events only.
const LATEST_MS: i64 = DAY_MS;
/// What was passed over may have lost its protection since then.
const LOOK_AGAIN: Duration = Duration::from_secs(3600);
const PAGE: u32 = 500;
/// If the clock jumps by more than this, somebody set it, perhaps wrongly.
const CLOCK_JUMP_MS: i64 = 3_600_000;
/// After this long a new time is taken for the truth.
const CLOCK_TRUSTED: Duration = Duration::from_secs(86_400);
/// Some file systems, such as Btrfs and ZFS, show the space of deleted files only
/// after a while. For so long it counts as free already.
const SHOWN_AFTER: Duration = Duration::from_secs(30);
/// Somebody may only be busy with the index. After this long files are deleted
/// without it, or the disk would fill up and nothing be recorded any more.
const WITHOUT_INDEX: Duration = Duration::from_secs(60);
/// More files than this that cannot be deleted are not single accidents.
const MOST_STUCK: usize = 10_000;

fn nothing_left(free: u64) -> String {
    format!(
        "only {:.1} GB free on the recording disk and there are no recordings left to delete",
        free as f64 / GB
    )
}

/// Deletes recordings that are too old or take too much space.
pub struct Retention {
    shared: Arc<Shared>,
    rules: Arc<Rules>,
    /// Up to where recordings were judged at some age, by camera and age.
    judged: HashMap<(String, i64), i64>,
    /// Up to where everything that is left is protected, and since when.
    passed: (i64, Instant),
    /// The same as far as anybody can guess, while the events cannot be read.
    guessed: i64,
    unknown: bool,
    /// Files that could not be deleted, so others have to go instead. Tried again
    /// after a while.
    stuck: HashSet<(String, i64)>,
    stuck_since: Instant,
    stuck_why: String,
    /// Deleted files that the index still has, because it cannot be written.
    gone: HashMap<(String, i64), Segment>,
    /// Since when the index cannot be used.
    index_fails: Option<Instant>,
    /// Space that was made but does not show yet, and since when.
    awaited: Vec<(Instant, u64)>,
    /// What the clock showed when it was looked at last.
    clock: Option<(i64, Instant)>,
    /// Since when the clock is not trusted, and for how long.
    doubt: Option<(Instant, Duration)>,
    /// Jumps of the clock before the start are known.
    recalled: bool,
    /// When the last recording ended before the start.
    newest_ms: Option<i64>,
    /// From when until when the clock was behind that. What was recorded then only
    /// looks old.
    behind: Option<(i64, i64)>,
}

impl Retention {
    /// `newest_ms` is when the last recording ended before the start.
    pub fn new(shared: Arc<Shared>, newest_ms: Option<i64>) -> Self {
        let rules = lock(&shared.rules).clone();
        Self {
            rules,
            shared,
            judged: HashMap::new(),
            passed: (i64::MIN, Instant::now()),
            guessed: i64::MIN,
            unknown: false,
            stuck: HashSet::new(),
            stuck_since: Instant::now(),
            stuck_why: String::new(),
            gone: HashMap::new(),
            index_fails: None,
            awaited: Vec::new(),
            clock: newest_ms.map(|ms| (ms, Instant::now())),
            doubt: None,
            recalled: false,
            newest_ms,
            behind: None,
        }
    }

    /// A computer whose battery is empty begins years ago, until the network tells
    /// the time. What it records until then must not go first as the oldest.
    fn look_at_clock(&mut self, now: i64) {
        /// The first file may have begun before the first look.
        const BEFORE_MS: i64 = 60_000;
        let known = self.newest_ms;
        if known.is_none_or(|newest| now >= newest.saturating_sub(CLOCK_JUMP_MS)) {
            return;
        }
        let (from, to) = self.behind.unwrap_or_else(|| {
            warn!("the clock is behind the last recording, what is recorded now is kept");
            (now - BEFORE_MS, now)
        });
        self.behind = Some((from.min(now - BEFORE_MS), to.max(now)));
    }

    /// Whether this only looks old.
    fn looks_old(&self, segment: &Segment) -> bool {
        self.behind
            .is_some_and(|(from, to)| (from..=to).contains(&segment.start_ms))
    }

    pub fn run(mut self) {
        let mut full_check = Instant::now();
        let mut first = true;
        while !self.shared.stopping() {
            self.look_at_clock(now_ms());
            let changed = self.renew_rules();
            if self.stuck_since.elapsed() >= LOOK_AGAIN {
                self.stuck.clear();
                self.stuck_since = Instant::now();
            }
            let full = first || changed || full_check.elapsed() >= Duration::from_secs(60);
            let root = self.shared.root.clone();
            let space = || -> Result<Space> { Ok(space(&root)?) };
            let result = Index::open(&self.rules.storage.recorder_db())
                .map_err(anyhow::Error::from)
                .and_then(|mut index| {
                    if full {
                        full_check = Instant::now();
                        self.by_age(&mut index, now_ms())?;
                        self.by_size(&mut index, now_ms())?;
                    }
                    self.by_free_space(&mut index, now_ms(), space)
                });
            first = false;
            let broken = result.is_err()
                || !self.gone.is_empty()
                || lock(&self.shared.index_error).is_some();
            let since = *self.index_fails.get_or_insert_with(Instant::now);
            if !broken {
                self.index_fails = None;
            }
            let helpless = !matches!(result, Ok(None));
            let blind = broken && helpless && since.elapsed() >= WITHOUT_INDEX;
            let result = if blind {
                self.by_files(space).and_then(|problem| match problem {
                    // There is enough space, but the index is still broken.
                    None => result.map(|_| None),
                    problem => Ok(problem),
                })
            } else {
                result
            };
            let error = match result {
                Ok(None) if self.stuck.is_empty() => None,
                Ok(None) => Some(format!("some old recordings {}", self.stuck_why)),
                Ok(Some(problem)) => Some(problem),
                Err(e) => {
                    self.shared.report_index(&e);
                    let what = if blind {
                        "the oldest recordings are deleted without the index"
                    } else {
                        "cannot free space"
                    };
                    Some(format!("{what}: {e:#}"))
                }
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

    /// Whether somebody changed the settings. Then everything is judged again.
    fn renew_rules(&mut self) -> bool {
        let rules = lock(&self.shared.rules).clone();
        let changed = !Arc::ptr_eq(&rules, &self.rules);
        if changed {
            self.rules = rules;
            self.judged.clear();
            self.passed.0 = i64::MIN;
            self.guessed = i64::MIN;
        }
        changed
    }

    /// Whether the clock can be used to tell how old something is. A computer
    /// whose clock runs years ahead must not delete everything at once.
    fn trusts_clock(&mut self, now: i64, at: Instant) -> bool {
        if let Some((before, then)) = self.clock.replace((now, at)) {
            let passed = i64::try_from((at - then).as_millis()).unwrap_or(i64::MAX);
            let jump = now - before - passed;
            if jump > CLOCK_JUMP_MS {
                warn!(
                    "the clock went forward by {} h, for a day nothing is deleted because of its age",
                    jump / 3_600_000
                );
                self.doubt = Some((at, CLOCK_TRUSTED));
            }
        }
        self.doubt = self.doubt.filter(|(since, long)| at - *since < *long);
        self.doubt.is_none()
    }

    /// Finds out whether the clock went forward by days shortly before the start.
    /// The last recording has the new time then and shows nothing.
    fn recall(&mut self, index: &Index, now: i64) -> Result<()> {
        const STEP_MS: i64 = 1_800_000;
        if self.recalled || self.clock.is_none() {
            // Without an earlier recording there is nothing to remember.
            self.recalled = true;
            return Ok(());
        }
        let mut at = now;
        while now - at < DAY_MS {
            let Some(earlier) = index.latest_before(at - STEP_MS)? else {
                break;
            };
            let gap = at - earlier.start_ms;
            if gap > DAY_MS + STEP_MS {
                warn!(
                    "nothing was recorded for {} days until lately, so the clock may be wrong and \
                     for a day nothing is deleted because of its age",
                    gap / DAY_MS
                );
                let passed = Duration::from_millis(u64::try_from(now - at).unwrap_or(0));
                self.doubt = Some((Instant::now(), CLOCK_TRUSTED.saturating_sub(passed)));
                break;
            }
            at = earlier.start_ms;
        }
        self.recalled = true;
        Ok(())
    }

    /// Leaves only what nothing protects. If the events cannot be read, nobody
    /// knows what is in the recordings, and all of them are protected for as long
    /// as something in them could be.
    fn unprotected(&mut self, segments: Vec<Segment>, now: i64) -> Vec<Segment> {
        let known = match self.known(&segments) {
            (known, None) => {
                self.unknown = false;
                Some(known)
            }
            (_, Some(e)) => {
                if !self.unknown {
                    warn!("cannot read events, recordings are kept without them: {e}");
                }
                self.unknown = true;
                None
            }
        };
        let nothing = Known::default();
        let mut left = segments;
        left.retain(|s| {
            let known = known.as_ref();
            let known = known.map(|k| k.get(&s.camera).unwrap_or(&nothing));
            !self.looks_old(s) && !self.rules.of(&s.camera).protects(s, known, now)
        });
        left
    }

    /// Of these, what has the least in it as far as anybody knows. For when room is
    /// needed and one of the databases cannot be read.
    fn guessed(&self, segments: &[Segment], now: i64) -> Vec<Segment> {
        let known = self.known(segments).0;
        let nothing = Known::default();
        let mut left = segments.to_vec();
        left.retain(|s| {
            let known = known.get(&s.camera).unwrap_or(&nothing);
            !self.looks_old(s) && !self.rules.of(&s.camera).protects(s, Some(known), now)
        });
        left
    }

    /// What happened while these were recorded, by camera, and what is missing in it.
    /// What somebody has marked is as good as an event.
    fn known(&self, segments: &[Segment]) -> (HashMap<String, Known>, Option<events::Error>) {
        // The analysis may never have run, and nobody may have marked anything.
        let there = |path: &Path| !matches!(path.try_exists(), Ok(false));
        let (events, marked) = (
            self.rules.storage.events_db(),
            self.rules.storage.bookmarks_db(),
        );
        let mut trouble = None;
        let events = match there(&events).then(|| Events::open_read_only(&events)) {
            Some(Err(e)) => {
                trouble = Some(e);
                None
            }
            other => other.and_then(Result::ok),
        };
        let marked = match there(&marked).then(|| Bookmarks::open_read_only(&marked)) {
            Some(Err(e)) => {
                trouble = Some(e);
                None
            }
            other => other.and_then(Result::ok),
        };
        let mut found: HashMap<String, Known> = HashMap::new();
        if events.is_none() && marked.is_none() {
            return (found, trouble);
        }
        let mut times: HashMap<&str, (i64, i64)> = HashMap::new();
        for s in segments {
            let (from, to) = self.rules.of(&s.camera).around(s);
            let all = times.entry(&s.camera).or_insert((from, to));
            *all = (all.0.min(from), all.1.max(to));
        }
        for (camera, (from, to)) in times {
            let mut known = Known::default();
            match events.as_ref().map(|e| e.known(camera, from, to)) {
                Some(Ok(seen)) => known = seen,
                Some(Err(e)) => trouble = Some(e),
                None => {}
            }
            match marked.as_ref().map(|m| m.times(camera, from, to)) {
                Some(Ok(marks)) => {
                    known.events.extend(marks);
                    known.events.sort_unstable();
                }
                Some(Err(e)) => trouble = Some(e),
                None => {}
            }
            found.insert(camera.to_owned(), known);
        }
        (found, trouble)
    }

    /// What should go first when there is no space: the oldest that nothing
    /// protects, or simply the oldest if only the last day is left of that.
    /// While the index is being filled, what it does not have yet may be older.
    fn least(&mut self, index: &Index, now: i64) -> Result<Vec<Segment>> {
        let complete = self.shared.complete_until_ms();
        if self.rules.differ() {
            if self.passed.1.elapsed() >= LOOK_AGAIN {
                self.passed = (i64::MIN, Instant::now());
                self.guessed = i64::MIN;
            }
            let until = complete.min(now - LATEST_MS);
            while !self.shared.stopping() {
                let from = self.passed.0.max(self.guessed);
                let page = index.oldest_since(None, from, until, PAGE)?;
                let Some(last) = page.last().map(|s| s.start_ms) else {
                    if from == self.passed.0 {
                        break;
                    }
                    let mut found = index.oldest_since(None, self.passed.0, until, PAGE)?;
                    // Perhaps the events can be read again.
                    self.unprotected(found.clone(), now);
                    if !self.unknown {
                        self.guessed = i64::MIN;
                        continue;
                    }
                    // Something seems to be in all of them, so the oldest goes.
                    found.retain(|s| !self.looks_old(s));
                    self.leave_stuck(&mut found);
                    if found.is_empty() {
                        break;
                    }
                    found.truncate(20);
                    return Ok(found);
                };
                let mut found = self.unprotected(page.clone(), now);
                self.leave_stuck(&mut found);
                if self.unknown {
                    // Room is needed now, but the next time may know better, so
                    // nothing is passed over for good.
                    if found.is_empty() {
                        found = self.guessed(&page, now);
                        self.leave_stuck(&mut found);
                    }
                    if let Some(first) = found.first() {
                        self.guessed = first.start_ms;
                        found.truncate(20);
                        return Ok(found);
                    }
                    self.guessed = last + 1;
                    continue;
                }
                if self.guessed != i64::MIN {
                    // Now it is known, also of those that were only guessed.
                    self.guessed = i64::MIN;
                    continue;
                }
                if let Some(first) = found.first() {
                    self.passed.0 = first.start_ms;
                    found.truncate(20);
                    return Ok(found);
                }
                self.passed.0 = last + 1;
            }
            if self.shared.stopping() {
                return Ok(Vec::new());
            }
        }
        let mut from = i64::MIN;
        let mut spare = self.behind.is_some();
        loop {
            let mut found = index.oldest_since(None, from, complete, PAGE)?;
            let Some(last) = found.last().map(|s| s.start_ms) else {
                if spare {
                    // Nothing else is left.
                    (spare, from) = (false, i64::MIN);
                    continue;
                }
                return Ok(found);
            };
            if spare {
                found.retain(|s| !self.looks_old(s));
            }
            self.leave_stuck(&mut found);
            if !found.is_empty() {
                found.truncate(20);
                return Ok(found);
            }
            from = last + 1;
        }
    }

    /// Leaves out what cannot be deleted, or was and is only still in the index.
    fn leave_stuck(&self, segments: &mut Vec<Segment>) {
        if !self.stuck.is_empty() || !self.gone.is_empty() {
            segments.retain(|s| {
                let key = (s.camera.clone(), s.start_ms);
                !self.stuck.contains(&key) && !self.gone.contains_key(&key)
            });
        }
    }

    /// Returns how many bytes that freed. What cannot be deleted is remembered,
    /// so that others can go instead.
    fn delete(&mut self, index: &mut Index, mut segments: Vec<Segment>) -> Result<i64> {
        let freed = self.delete_files(&mut segments)?;
        if let Err(e) = index.remove(&segments) {
            if self.gone.is_empty() {
                warn!("deleted recordings stay in the index for now: {e}");
            }
            self.shared.report_index(&e.into());
            let gone = segments.into_iter();
            self.gone
                .extend(gone.map(|s| ((s.camera.clone(), s.start_ms), s)));
        }
        Ok(freed)
    }

    /// Tries again to remove from the index what is gone.
    fn forget_gone(&mut self, index: &mut Index) {
        if self.gone.is_empty() {
            return;
        }
        let gone: Vec<_> = self.gone.values().cloned().collect();
        if index.remove(&gone).is_ok() {
            self.gone.clear();
        }
    }

    /// Leaves only those that are gone now, and returns how large they were.
    fn delete_files(&mut self, segments: &mut Vec<Segment>) -> Result<i64> {
        self.shared.check_disk()?;
        self.leave_stuck(segments);
        ensure!(self.stuck.len() < MOST_STUCK, "{}", self.stuck_why);
        segments.retain(|s| {
            let path = s.path(&self.shared.root);
            if let Err(e) = fs::remove_file(&path)
                && e.kind() != io::ErrorKind::NotFound
            {
                if self.stuck.is_empty() {
                    warn!("cannot delete {}: {e}", path.display());
                }
                self.stuck_why = format!("cannot be deleted: {e}");
                self.stuck.insert((s.camera.clone(), s.start_ms));
                return false;
            }
            // Both fail, as they should, while something is left inside.
            for dir in path.ancestors().skip(1).take(2) {
                if fs::remove_dir(dir).is_err() {
                    break;
                }
            }
            true
        });
        Ok(segments.iter().map(|s| s.bytes).sum())
    }

    pub fn by_age(&mut self, index: &mut Index, now: i64) -> Result<()> {
        self.recall(index, now)?;
        if !self.trusts_clock(now, Instant::now()) {
            return Ok(());
        }
        for name in recorded_cameras(&self.shared.root)? {
            let limits = self.rules.of(&name).limits();
            for (place, limit) in limits.iter().enumerate() {
                let last = place + 1 == limits.len();
                let before = now - limit;
                let key = (name.clone(), *limit);
                let mut reached = i64::MIN;
                loop {
                    // At the last one all go, whatever was judged before.
                    let from = match self.judged.get(&key) {
                        Some(judged) if !last => *judged,
                        _ => reached,
                    };
                    let mut old = index.oldest_since(Some(&name), from, before, PAGE)?;
                    old.retain(|s| s.end_ms() <= before);
                    let Some(newest) = old.last().map(|s| s.start_ms) else {
                        break;
                    };
                    if self.shared.stopping() {
                        return Ok(());
                    }
                    if !last {
                        old = self.unprotected(old, now);
                    }
                    self.delete(index, old)?;
                    reached = newest + 1;
                    if !last && self.unknown {
                        // To be judged when the events can be read again.
                        break;
                    }
                    if !last {
                        self.judged.insert(key.clone(), newest + 1);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn by_size(&mut self, index: &mut Index, now: i64) -> Result<()> {
        self.forget_gone(index);
        let Some(max) = self.rules.storage.max_gb else {
            return Ok(());
        };
        let gone: i64 = self.gone.values().map(|s| s.bytes).sum();
        let mut excess = index.total_bytes()? - gone - (max * GB) as i64;
        while excess > 0 && !self.shared.stopping() {
            let mut old = self.least(index, now)?;
            let mut sum = 0;
            old.retain(|s| {
                let needed = sum < excess;
                sum += if needed { s.bytes } else { 0 };
                needed
            });
            if old.is_empty() {
                break;
            }
            excess -= self.delete(index, old)?;
        }
        Ok(())
    }

    /// How much has to be free. More than there is could never be reached, however
    /// much is deleted.
    fn wanted(&self, space: Space) -> u64 {
        let wanted = (self.rules.storage.min_free_gb * GB) as u64;
        wanted.min(space.all / 2)
    }

    /// Space that will show soon.
    fn awaited(&mut self) -> u64 {
        self.awaited
            .retain(|(since, _)| since.elapsed() < SHOWN_AFTER);
        self.awaited.iter().map(|(_, bytes)| bytes).sum()
    }

    /// Remembers what does not show yet of the space that was made.
    fn await_space(&mut self, freed: i64, before: u64, after: u64) {
        let freed = u64::try_from(freed).unwrap_or(0);
        let missing = freed.saturating_sub(after.saturating_sub(before));
        if missing > 0 {
            self.awaited.push((Instant::now(), missing));
        }
    }

    /// Returns a description of the problem if there is nothing left to delete.
    pub fn by_free_space(
        &mut self,
        index: &mut Index,
        now: i64,
        space: impl Fn() -> Result<Space>,
    ) -> Result<Option<String>> {
        self.forget_gone(index);
        let wanted = self.wanted(space()?);
        let mut free = space()?.free;
        let mut deleted = 0;
        let comparing = self.shared.complete_until_ms() != i64::MAX;
        while free.saturating_add(self.awaited()) < wanted {
            if self.shared.stopping() {
                return Ok(None);
            }
            let old = self.least(index, now)?;
            if old.is_empty() && self.shared.stopping() {
                return Ok(None);
            }
            if old.is_empty() {
                if comparing {
                    // Soon there will be something.
                    return Ok(None);
                }
                return Ok(Some(nothing_left(free)));
            }
            deleted += old.len();
            let freed = self.delete(index, old)?;
            let before = std::mem::replace(&mut free, space()?.free);
            self.await_space(freed, before, free);
        }
        if deleted > 0 {
            info!("deleted {deleted} segments to free space");
        }
        Ok(None)
    }

    /// The same without the index, when that cannot be used. Nobody knows then what
    /// is worth more, so simply the oldest files go.
    fn by_files(&mut self, space: impl Fn() -> Result<Space>) -> Result<Option<String>> {
        let wanted = self.wanted(space()?);
        let mut free = space()?.free;
        if free.saturating_add(self.awaited()) >= wanted {
            return Ok(None);
        }
        let root = self.shared.root.clone();
        let hours = hours(&root, &recorded_cameras(&root)?, &mut 0);
        // What only looks old goes last.
        let spares: &[bool] = if self.behind.is_some() {
            &[true, false]
        } else {
            &[false]
        };
        for spare in spares {
            for (_, camera, dir) in &hours {
                let mut files = Vec::new();
                for path in entries(dir).unwrap_or_default() {
                    let Some(start_ms) = index::start_from_path(&path) else {
                        continue;
                    };
                    let bytes = fs::metadata(&path).map_or(0, |m| m.len());
                    let bytes = i64::try_from(bytes).unwrap_or(0);
                    files.push(Segment {
                        camera: camera.clone(),
                        start_ms,
                        bytes,
                        done: true,
                        ..Segment::default()
                    });
                }
                files.retain(|s| !self.shared.may_grow(s) && !(*spare && self.looks_old(s)));
                files.sort_by_key(|s| s.start_ms);
                for some in files.chunks(20) {
                    let mut some = some.to_vec();
                    let freed = self.delete_files(&mut some)?;
                    for s in some {
                        self.shared.deleted(s.clone());
                        self.gone.insert((s.camera.clone(), s.start_ms), s);
                    }
                    let before = std::mem::replace(&mut free, space()?.free);
                    self.await_space(freed, before, free);
                    if free.saturating_add(self.awaited()) >= wanted || self.shared.stopping() {
                        return Ok(None);
                    }
                }
            }
        }
        Ok(Some(nothing_left(free)))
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

    fn reconcile(shared: &Shared, index: &mut Index, suspects: &[Segment]) -> Result<usize> {
        super::reconcile(shared, shared.comparison(), index, suspects)
    }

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
                shared: Arc::new(Shared::plain(&root)),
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
            let data = self.dir.path().display();
            let text = format!(
                "[storage]\nrecordings='/r'\ndata='{data}'\n{storage}\n\
                 [[camera]]\nname='a'\nmain='rtsp://h/'\nsub='rtsp://h/2'\n\
                 [[camera]]\nname='b'\nmain='rtsp://h/'\nkeep_days=10"
            );
            let config = Config::parse(&text, |_| None).unwrap();
            *lock(&self.shared.rules) = Arc::new(Rules::new(&config));
            Retention::new(self.shared.clone(), None)
        }
        /// The analysis saw all of camera a and events at these seconds.
        fn analysed(&self, seconds: &[i64]) {
            let mut events = Events::open(&self.dir.path().join("events.db")).unwrap();
            let watched = events::Span {
                camera: "a".into(),
                motion: false,
                start_ms: 0,
                end_ms: i64::MAX / 2,
            };
            events.apply(&[events::Change::Span(watched)]).unwrap();
            for (id, s) in (1..).zip(seconds) {
                let event = events::Event {
                    id,
                    camera: "a".into(),
                    object: config::Object::Person,
                    start_ms: T0 + s * 1000,
                    last_ms: T0 + s * 1000 + 2000,
                    end_ms: Some(T0 + s * 1000 + 2000),
                    score: 0.9,
                    best_ms: T0 + s * 1000,
                    area: events::Area::default(),
                    zones: vec![],
                    speed: None,
                    description: None,
                    recognised: events::Recognised::default(),
                };
                events.apply(&[events::Change::Event(event)]).unwrap();
            }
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
            damage: Some((1000, 2000)),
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
            damage: Some((1000, 2000)),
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
        let (index, found) = open_index(&path, &f.shared.root).unwrap();
        assert_eq!((index.total_bytes().unwrap(), found.len()), (0, 0));
        assert!(f.dir.path().join("broken.db.damaged").exists());
    }

    #[test]
    fn damage_inside_the_index_is_found_when_it_is_read() {
        let mut f = Fixture::new();
        for s in 0..200 {
            f.file("a", T0 + s * 10_000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let path = f.dir.path().join("recorder.db");
        drop(std::mem::replace(
            &mut f.index,
            Index::open(&f.dir.path().join("other.db")).unwrap(),
        ));
        // The first page stays as it is, so the file can still be opened.
        let mut bytes = fs::read(&path).unwrap();
        bytes[4096..].fill(0x55);
        fs::write(&path, bytes).unwrap();
        assert!(suspects(&Index::open(&path).unwrap(), &f.shared.root).is_err());
        let (mut index, found) = open_index(&path, &f.shared.root).unwrap();
        assert!(found.is_empty());
        assert_eq!(reconcile(&f.shared, &mut index, &[]).unwrap(), 0);
        assert_eq!(
            index.starting_between("a", 0, i64::MAX, 999).unwrap().len(),
            200
        );
    }

    #[test]
    fn one_bad_file_does_not_hide_the_others() {
        let mut f = Fixture::new();
        f.file("a", T0 + 10_000, b"");
        // Can be opened by nobody as a file, whoever runs this.
        let bad = index::path(&f.shared.root, "a", T0);
        fs::create_dir(&bad).unwrap();
        let row = Segment {
            camera: "a".into(),
            start_ms: T0,
            ..Segment::default()
        };
        f.index.save([&row]).unwrap();
        let list = suspects(&f.index, &f.shared.root).unwrap();
        assert_eq!(reconcile(&f.shared, &mut f.index, &list).unwrap(), 1);
        assert_eq!(f.starts("a"), [0, 10]);
    }

    #[test]
    fn a_file_that_cannot_be_deleted_does_not_stop_the_rest() {
        let mut f = Fixture::new();
        for s in 0..60 {
            f.file("a", T0 + s * 10_000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        // Directories cannot be deleted like files, whoever runs this.
        for s in 0..25 {
            let path = index::path(&f.shared.root, "a", T0 + s * 10_000);
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
        }
        let mut r = f.retention("min_free_gb=1");
        let left = Cell::new(4);
        let space = || {
            left.set(left.get() - 1);
            Ok(Space {
                free: if left.get() > 0 { 0 } else { 2_000_000_000 },
                all: 9_000_000_000,
            })
        };
        assert_eq!(r.by_free_space(&mut f.index, T0, space).unwrap(), None);
        assert_eq!(f.starts("a").len(), 45, "25 stuck, but 15 others gone");
        assert_eq!(r.stuck.len(), 25);
        assert!(r.stuck_why.contains("cannot be deleted"));
        // By age all of the others go, and it comes to an end.
        let mut r = f.retention("keep_days=1");
        r.by_age(&mut f.index, T0 + 9 * DAY_S * 1000).unwrap();
        assert_eq!((f.starts("a").len(), r.stuck.len()), (25, 25));
    }

    #[test]
    fn a_clock_that_runs_ahead_deletes_nothing_for_a_day() {
        let mut f = Fixture::new();
        f.file("a", T0, b"");
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let mut r = f.retention("keep_days=1");
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        let later = T0 + 3000 * DAY_S * 1000;
        r.by_age(&mut f.index, later).unwrap();
        r.by_age(&mut f.index, later + 60_000).unwrap();
        assert_eq!(f.starts("a"), [0]);
        // Whoever set it has had time to notice.
        let day = CLOCK_TRUSTED + Duration::from_secs(1);
        let now = later + 86_401_000;
        assert!(r.trusts_clock(now, Instant::now() + day));
        // The same after a start, compared with the last recording.
        let mut r = Retention::new(f.shared.clone(), Some(T0));
        r.by_age(&mut f.index, later).unwrap();
        assert_eq!(f.starts("a"), [0]);
    }

    #[test]
    fn what_is_recorded_while_the_clock_is_behind_does_not_go_first() {
        let mut f = Fixture::new();
        // The battery is empty, so the computer began two years ago.
        let wrong = -730 * DAY_S;
        for s in [0, 10, 20, wrong + 1, wrong + 11] {
            f.file("a", T0 + s * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let one = f.index.total_bytes().unwrap() / 5;
        let limit = |n: i64| format!("keep_events_days=30\nmax_gb={}", (n * one) as f64 / GB);
        let rules = |f: &Fixture, n| f.retention(&limit(n)).rules;
        f.retention(&limit(4));
        let mut r = Retention::new(f.shared.clone(), Some(T0 + 30_000));
        let now = T0 + (wrong + 21) * 1000;
        r.look_at_clock(T0 + wrong * 1000);
        r.look_at_clock(now);
        r.by_size(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [wrong + 1, wrong + 11, 10, 20]);

        // The right time came from the network. They are still not the oldest.
        let now = T0 + 3 * DAY_S * 1000;
        r.look_at_clock(now);
        r.rules = rules(&f, 3);
        r.by_size(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [wrong + 1, wrong + 11, 20]);
        // When nothing else is left, they have to go as well.
        r.rules = rules(&f, 1);
        r.by_size(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [wrong + 11]);
    }

    /// Files of camera a on the disk, whatever the index says.
    fn on_disk(f: &Fixture, seconds: i64) -> usize {
        let there = |s: &i64| index::path(&f.shared.root, "a", T0 + s * 1000).exists();
        (0..seconds).step_by(10).filter(there).count()
    }

    #[test]
    fn an_index_that_cannot_be_changed_does_not_stop_freeing() {
        let mut f = Fixture::new();
        for s in 0..60 {
            f.file("a", T0 + s * 10_000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        // Like on a disk that has become read-only.
        let mut broken = Index::open_read_only(&f.dir.path().join("recorder.db")).unwrap();
        let mut r = f.retention("min_free_gb=1");
        let checks = Cell::new(0);
        let recovers = || {
            checks.set(checks.get() + 1);
            Ok(Space {
                free: if checks.get() % 4 == 0 {
                    2_000_000_000
                } else {
                    0
                },
                all: 9_000_000_000,
            })
        };
        assert_eq!(r.by_free_space(&mut broken, T0, recovers).unwrap(), None);
        assert_eq!(on_disk(&f, 600), 20, "two times 20 are gone");
        assert_eq!(f.starts("a").len(), 60);
        // They do not count again when there is a limit for the size.
        let one = f.index.total_bytes().unwrap() / 60;
        r.rules = f
            .retention(&format!("max_gb={}", (21 * one) as f64 / GB))
            .rules;
        r.by_size(&mut broken, T0).unwrap();
        assert_eq!(on_disk(&f, 600), 20);
        // As soon as the index can be written, they are gone there as well.
        r.by_size(&mut f.index, T0).unwrap();
        assert_eq!(f.starts("a").len(), 20);
    }

    #[test]
    fn without_an_index_the_oldest_files_go() {
        let f = Fixture::new();
        for s in 0..30 {
            f.file("a", T0 + s * 10_000, b"");
            f.file("b", T0 + s * 10_000 + 1, b"");
        }
        // Still being written, and finished but not in the index.
        let own = |s: i64, done| {
            let segment = Segment {
                camera: "a".into(),
                start_ms: T0 + s * 1000,
                done,
                ..Segment::default()
            };
            f.shared.own(segment.path(&f.shared.root));
            f.shared.change(segment);
        };
        own(0, false);
        own(10, true);
        let mut r = f.retention("min_free_gb=1");
        let checks = Cell::new(0);
        let recovers = || {
            checks.set(checks.get() + 1);
            Ok(Space {
                free: if checks.get() > 2 { 2_000_000_000 } else { 0 },
                all: 9_000_000_000,
            })
        };
        assert_eq!(r.by_files(recovers).unwrap(), None);
        assert_eq!(on_disk(&f, 300), 10);
        assert!(index::path(&f.shared.root, "a", T0).exists());
        // What never came into the index does not get there any more.
        let changes = f.shared.take_changes();
        assert_eq!((changes.saved.len(), changes.gone.len()), (1, 20));
        let full = || {
            Ok(Space {
                free: 0,
                all: 9_000_000_000,
            })
        };
        // Only the open one stays.
        let problem = r.by_files(full).unwrap();
        assert!(problem.unwrap().contains("no recordings left"));
        assert_eq!(on_disk(&f, 300), 1);
    }

    #[test]
    fn recordings_from_the_future_do_not_make_the_clock_look_wrong() {
        let mut f = Fixture::new();
        let day = DAY_S * 1000;
        assert_eq!(newest_before(&f.index, T0).unwrap(), None);
        f.file("a", T0, b"");
        f.file("a", T0 + 900 * day, b"");
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let newest = |now| newest_before(&f.index, now).unwrap();
        assert_eq!(newest(T0 + 60_000), Some(T0 + 10_000));
        // This says nothing, so the clock may be behind.
        assert_eq!(newest(T0 - day), Some(T0 + 900 * day + 10_000));
    }

    #[test]
    fn a_disk_that_shows_free_space_later_does_not_lose_more() {
        let mut f = Fixture::new();
        for s in 0..90 {
            f.file("a", T0 + s * 10_000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let one = f.index.total_bytes().unwrap() / 90;
        // Btrfs and ZFS show it only after some seconds.
        let late = || {
            Ok(Space {
                free: 0,
                all: 9_000_000_000,
            })
        };
        let mut r = f.retention(&format!("min_free_gb={}", (30 * one) as f64 / GB));
        assert_eq!(r.by_free_space(&mut f.index, T0, late).unwrap(), None);
        assert_eq!(f.starts("a").len(), 50, "two times 20 are enough");
        assert_eq!(r.by_free_space(&mut f.index, T0, late).unwrap(), None);
        assert_eq!(f.starts("a").len(), 50, "the same a moment later");
    }

    #[test]
    fn a_clock_that_ran_ahead_is_not_forgotten_at_a_start() {
        let mut f = Fixture::new();
        let later = 3000 * DAY_S;
        for s in [0, 10, later, later + 10] {
            f.file("a", T0 + s * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        f.retention("keep_days=1");
        // The last recording was already made with the wrong time.
        let last = T0 + (later + 20) * 1000;
        let mut r = Retention::new(f.shared.clone(), Some(last));
        r.by_age(&mut f.index, last + 60_000).unwrap();
        assert_eq!(f.starts("a"), [0, 10, later, later + 10]);
        // A day after the jump it is taken for the truth.
        let now = last + DAY_S * 1000 - 5000;
        let mut r = Retention::new(f.shared.clone(), Some(now));
        r.by_age(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [later + 10]);
    }

    #[test]
    fn recordings_of_a_camera_without_a_directory_are_forgotten() {
        let mut f = Fixture::new();
        f.file("a", T0, b"");
        let of = |camera: &str| Segment {
            camera: camera.into(),
            start_ms: T0,
            done: true,
            ..Segment::default()
        };
        f.index.save([&of("b"), &of("z")]).unwrap();
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        assert_eq!(f.starts("a"), [0]);
        assert_eq!((f.starts("b").len(), f.starts("z").len()), (0, 0));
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
        let mut r = f.retention("keep_days=1");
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

    const DAY_S: i64 = 86_400;

    #[test]
    fn recordings_with_events_stay_longer() {
        let mut f = Fixture::new();
        for d in [0, 5, 20, 40] {
            for s in [0, 10, 20, 30] {
                f.file("a", T0 + (s - d * DAY_S) * 1000, b"");
            }
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        // In the second one of each four.
        f.analysed(&[0, 5, 20, 40].map(|d| 16 - d * DAY_S));
        let mut r =
            f.retention("keep_days=1\nkeep_events_days=30\nbefore_event_s=0\nafter_event_s=0");
        let now = T0 + 60_000;
        r.by_age(&mut f.index, now).unwrap();
        let left = [-20 * DAY_S + 10, -5 * DAY_S + 10, 0, 10, 20, 30];
        assert_eq!(f.starts("a"), left);
        // Nothing is judged twice, but everything goes at the last limit.
        r.clock = None;
        r.by_age(&mut f.index, now + 11 * DAY_S * 1000).unwrap();
        assert_eq!(f.starts("a"), [-5 * DAY_S + 10, 10]);

        // Other settings count at once and for all.
        let mut stricter = f.retention("keep_days=1");
        std::mem::swap(&mut r.judged, &mut stricter.judged);
        assert!(r.renew_rules());
        r.by_age(&mut f.index, now + 11 * DAY_S * 1000).unwrap();
        assert!(f.starts("a").is_empty());
    }

    #[test]
    fn what_nobody_judged_is_kept_like_an_event() {
        let mut f = Fixture::new();
        for d in [0, 5, 40] {
            f.file("a", T0 - d * DAY_S * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let mut r = f.retention("keep_days=1\nkeep_events_days=30");
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        assert_eq!(f.starts("a"), [-5 * DAY_S, 0]);
        // A damaged database is no reason to delete anything.
        fs::write(f.dir.path().join("events.db"), vec![0x55; 8192]).unwrap();
        r.judged.clear();
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        assert!(r.unknown);
        assert_eq!(f.starts("a"), [-5 * DAY_S, 0]);
    }

    #[test]
    fn what_somebody_marked_is_kept_like_an_event() {
        let mut f = Fixture::new();
        for camera in ["a", "b"] {
            for d in [0, 5, 6, 40] {
                f.file(camera, T0 - d * DAY_S * 1000, b"");
            }
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        // Nothing looks at camera b, so there may be no events at all.
        let mark = |f: &Fixture, camera: &str, day: i64| {
            let at = T0 - day * DAY_S * 1000 + 5000;
            let bookmark = events::Bookmark {
                camera: camera.into(),
                start_ms: at,
                end_ms: at,
                ..Default::default()
            };
            let path = f.dir.path().join("bookmarks.db");
            Bookmarks::open(&path).unwrap().add(&bookmark, 0).unwrap();
        };
        mark(&f, "b", 5);
        mark(&f, "b", 40);
        let rules = "keep_days=1\nkeep_events_days=30\nbefore_event_s=0\nafter_event_s=0";
        let text = format!(
            "[storage]\nrecordings='/r'\ndata='{}'\n{rules}\n[[camera]]\nname='b'\nmain='rtsp://h/'",
            f.dir.path().display()
        );
        let config = Config::parse(&text, |_| None).unwrap();
        *lock(&f.shared.rules) = Arc::new(Rules::new(&config));
        let mut r = Retention::new(f.shared.clone(), None);
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        assert_eq!(f.starts("b"), [-5 * DAY_S, 0]);
        // The same beside events.
        f.analysed(&[]);
        mark(&f, "a", 6);
        let mut r = f.retention(rules);
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        assert_eq!(f.starts("a"), [-6 * DAY_S, 0]);
        // Nobody knows what was marked if that cannot be read.
        fs::write(f.dir.path().join("bookmarks.db"), vec![0x55; 8192]).unwrap();
        let mut r = f.retention(rules);
        r.by_age(&mut f.index, T0 + 60_000).unwrap();
        assert!(r.unknown);
        assert_eq!(f.starts("a"), [-6 * DAY_S, 0]);
    }

    #[test]
    fn events_are_the_last_to_make_room() {
        let mut f = Fixture::new();
        // Seven older than a day, events in the first and third, and one new.
        for s in (0..7).map(|s| s * 10 - 3 * DAY_S).chain([0]) {
            f.file("a", T0 + s * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        f.analysed(&[4 - 3 * DAY_S, 24 - 3 * DAY_S]);
        let one = f.index.total_bytes().unwrap() / 8;
        let now = T0 + 60_000;
        let limit = |n: i64| {
            let max = (n * one) as f64 / GB;
            format!("keep_events_days=30\nbefore_event_s=0\nafter_event_s=0\nmax_gb={max}")
        };
        let mut r = f.retention(&limit(4));
        r.by_size(&mut f.index, now).unwrap();
        let old = |s: i64| s - 3 * DAY_S;
        assert_eq!(f.starts("a"), [old(0), old(20), old(60), 0]);
        // The latest day is worth more than old events.
        let mut r = f.retention(&limit(2));
        r.by_size(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [old(20), 0]);
    }

    #[test]
    fn events_stay_the_last_to_go_if_only_the_bookmarks_are_damaged() {
        let mut f = Fixture::new();
        let old = |s: i64| s - 3 * DAY_S;
        for s in [0, 10, 20, 30] {
            f.file("a", T0 + old(s) * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        f.analysed(&[old(4), old(14)]);
        fs::write(f.dir.path().join("bookmarks.db"), vec![0x55; 8192]).unwrap();
        let max = (3 * f.index.total_bytes().unwrap() / 4) as f64 / GB;
        let mut r = f.retention(&format!(
            "keep_events_days=30\nbefore_event_s=0\nafter_event_s=0\nmax_gb={max}"
        ));
        r.by_size(&mut f.index, T0 + 60_000).unwrap();
        assert!(r.unknown);
        assert_eq!(f.starts("a"), [old(0), old(10), old(30)]);
    }

    #[test]
    fn many_events_do_not_hide_what_has_nothing_in_it() {
        let mut f = Fixture::new();
        let many = i64::from(PAGE) + 20;
        let old = |s: i64| s - 3 * DAY_S;
        for i in 0..many + 2 {
            f.file("a", T0 + old(i * 10) * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        // Something was seen in all but the last two.
        f.analysed(&(0..many).map(|i| old(i * 10 + 4)).collect::<Vec<_>>());
        let (marks, good) = (f.dir.path().join("bookmarks.db"), vec![0x55; 8192]);
        fs::write(&marks, good).unwrap();
        let mut r = f.retention("keep_events_days=30\nbefore_event_s=0\nafter_event_s=0");
        let now = T0 + 60_000;
        let starts = |found: Vec<Segment>| -> Vec<i64> {
            found.iter().map(|s| (s.start_ms - T0) / 1000).collect()
        };
        let rest = [old(many * 10), old(many * 10 + 10)];
        for _ in 0..2 {
            assert_eq!(starts(r.least(&f.index, now).unwrap()), rest);
        }
        // If nothing else is left, the oldest event goes.
        for s in rest {
            f.index
                .remove(&[Segment {
                    camera: "a".into(),
                    start_ms: T0 + s * 1000,
                    ..Segment::default()
                }])
                .unwrap();
        }
        assert_eq!(starts(r.least(&f.index, now).unwrap())[0], old(0));
        // As soon as everything can be read, nothing is only guessed.
        fs::remove_file(&marks).unwrap();
        r.least(&f.index, now).unwrap();
        assert_eq!((r.unknown, r.guessed), (false, i64::MIN));
    }

    #[test]
    fn events_that_cannot_be_read_once_are_not_forgotten() {
        let mut f = Fixture::new();
        // Four older than a day, events in the first two.
        let old = |s: i64| s - 3 * DAY_S;
        for s in [0, 10, 20, 30] {
            f.file("a", T0 + old(s) * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        f.analysed(&[old(4), old(14)]);
        let one = f.index.total_bytes().unwrap() / 4;
        let now = T0 + 60_000;
        let limit = |n: i64| {
            let max = (n * one) as f64 / GB;
            format!("keep_events_days=30\nbefore_event_s=0\nafter_event_s=0\nmax_gb={max}")
        };
        let mut r = f.retention(&limit(3));
        let (db, aside) = (f.dir.path().join("events.db"), f.dir.path().join("aside"));
        fs::rename(&db, &aside).unwrap();
        fs::write(&db, vec![0x55; 8192]).unwrap();
        r.by_size(&mut f.index, now).unwrap();
        assert!(r.unknown);
        // Room is needed all the same.
        assert_eq!(f.starts("a"), [old(10), old(20), old(30)]);

        fs::copy(&aside, &db).unwrap();
        r.rules = f.retention(&limit(2)).rules;
        r.by_size(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [old(10), old(30)]);

        // What was found to be protected before is not the first to go.
        fs::write(&db, vec![0x55; 8192]).unwrap();
        r.rules = f.retention(&limit(1)).rules;
        r.by_size(&mut f.index, now).unwrap();
        assert_eq!(f.starts("a"), [old(10)]);
    }

    #[test]
    fn nothing_is_chosen_in_a_hurry_at_the_end() {
        let mut f = Fixture::new();
        f.file("a", T0 - 3 * DAY_S * 1000, b"");
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        f.analysed(&[4 - 3 * DAY_S]);
        let mut r = f.retention("keep_events_days=30");
        f.shared.stop();
        assert!(r.least(&f.index, T0).unwrap().is_empty());
    }

    #[test]
    fn oldest_recordings_of_all_cameras_go_first() {
        let mut f = Fixture::new();
        for (camera, s) in [("a", 0), ("b", 5), ("a", 10), ("b", 15)] {
            f.file(camera, T0 + s * 1000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let one = f.index.total_bytes().unwrap() / 4;
        let mut r = f.retention(&format!("max_gb={}", (2 * one) as f64 / GB));
        r.by_size(&mut f.index, T0 + 60_000).unwrap();
        assert_eq!((f.starts("a"), f.starts("b")), (vec![10], vec![15]));
        assert!(!index::path(&f.shared.root, "a", T0).exists());
    }

    #[test]
    fn a_new_index_does_not_cost_what_was_just_recorded() {
        let mut f = Fixture::new();
        f.file("a", T0 + 3_600_000, b"");
        f.file("b", T0, b"");
        // The index was lost, and only what was recorded since then is in it.
        let new = T0 + 2 * DAY_S * 1000;
        f.file("a", new, b"");
        let row = recover(&f.shared.root, "a", new, None).unwrap().unwrap();
        f.index.save([&row]).unwrap();
        f.shared.compare_anew();

        let mut r = f.retention("min_free_gb=1");
        let checks = Cell::new(0);
        let full = || {
            checks.set(checks.get() + 1);
            Ok(Space {
                free: if checks.get() > 2 { 2_000_000_000 } else { 0 },
                all: 9_000_000_000,
            })
        };
        assert_eq!(r.by_free_space(&mut f.index, new, full).unwrap(), None);
        assert_eq!(f.starts("a"), [2 * DAY_S]);

        // As far as the disk has been compared, the oldest go as always.
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        assert_eq!(f.shared.complete_until_ms(), T0 + 3_600_000);
        f.shared.compared(f.shared.comparison());
        assert_eq!(f.starts("a"), [3600, 2 * DAY_S]);
        let mut r = f.retention(&format!("max_gb={}", 2.0 * row.bytes as f64 / GB));
        r.by_size(&mut f.index, new).unwrap();
        assert_eq!(
            (f.starts("a"), f.starts("b")),
            (vec![3600, 2 * DAY_S], vec![])
        );
    }

    #[test]
    fn an_older_comparison_says_nothing_about_a_new_index() {
        let f = Fixture::new();
        f.file("a", T0, b"");
        f.file("a", T0 + 3_600_000, b"");
        let path = f.dir.path().join("recorder.db");
        let (old, mut old_index) = (f.shared.comparison(), Index::open(&path).unwrap());
        // It is damaged and replaced while somebody still compares it.
        put_aside(&path).unwrap();
        let new = f.shared.compare_anew();
        super::reconcile(&f.shared, old, &mut old_index, &[]).unwrap();
        f.shared.compared(old);
        assert_eq!(f.shared.complete_until_ms(), i64::MIN);

        f.shared.compared(new);
        assert_eq!(f.shared.complete_until_ms(), i64::MAX);
    }

    #[test]
    fn space_is_freed_until_the_limit_and_failure_is_reported() {
        let mut f = Fixture::new();
        for s in 0..30 {
            f.file("a", T0 + s * 10_000, b"");
        }
        reconcile(&f.shared, &mut f.index, &[]).unwrap();
        let mut r = f.retention("min_free_gb=1");
        let checks = Cell::new(0);
        let recovers = || {
            checks.set(checks.get() + 1);
            Ok(Space {
                free: if checks.get() > 2 { 2_000_000_000 } else { 0 },
                all: 9_000_000_000,
            })
        };
        assert_eq!(r.by_free_space(&mut f.index, T0, recovers).unwrap(), None);
        assert_eq!(f.starts("a").len(), 10);
        // A limit larger than the disk does not cost all recordings.
        let small = || {
            Ok(Space {
                free: 300_000_000,
                all: 500_000_000,
            })
        };
        assert_eq!(r.by_free_space(&mut f.index, T0, small).unwrap(), None);
        assert_eq!(f.starts("a").len(), 10);
        let full = || {
            Ok(Space {
                free: 0,
                all: 9_000_000_000,
            })
        };
        let problem = r.by_free_space(&mut f.index, T0, full).unwrap();
        assert!(problem.unwrap().contains("no recordings left"));
        assert_eq!(f.starts("a").len(), 0);
    }
}
