//! Keeps a copy of what matters in another place, for when somebody takes the recorder
//! away or its disk breaks.
//!
//! The files are copied as they are, under the names they have here, some seconds after
//! they were finished. So whoever puts them back into the directory for recordings has
//! them in the program again.
//!
//! This only reads. If the other place is slow or gone, the recorder does not notice.

mod dav;
mod store;

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use config::{Config, Copies};
use dav::{Place, Trouble};
use events::{Bookmarks, Events};
use index::{Index, Segment};
use serde_json::{Value, json};
use store::Store;
use tracing::{info, warn};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
/// What is looked at again and again, because events begin and go on.
const RECENT_MS: i64 = 15 * MINUTE_MS;
/// By then everybody has judged a recording. Less than what is recent.
const SETTLED_MS: i64 = 10 * MINUTE_MS;
/// Older times are looked at once, in the meantime.
const SETTLE_EVERY_MS: i64 = 5 * MINUTE_MS;
/// After so many the latest come first again.
const AT_ONCE: usize = 10;
/// Old copies that are removed in one go.
const REMOVED: usize = 20;
/// More are not given up for a single new one.
const MOST_GIVEN_UP: u32 = 500;
const LOOK: Duration = Duration::from_secs(3);
/// After an error.
const REST: Duration = Duration::from_secs(30);
/// A short trouble is nobody's concern.
const TOLD_MS: i64 = 10 * MINUTE_MS;
/// Tells whoever finds it what this is, and shows at once whether writing works.
const NOTE: &str = "about-these-copies.txt";

/// How it goes, for the page.
#[derive(Default)]
pub struct State(Mutex<Progress>);

#[derive(Default, Clone)]
struct Progress {
    on: bool,
    /// The end of the last recording that was copied.
    last_ms: Option<i64>,
    error: Option<String>,
    failing_since_ms: Option<i64>,
    /// Something could be written there.
    works: bool,
    bytes: i64,
    oldest_ms: Option<i64>,
}

impl State {
    fn change(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn now(&self) -> Progress {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.clone()
    }

    pub fn shown(&self) -> Value {
        let p = self.now();
        if !p.on {
            return Value::Null;
        }
        json!({
            "time_ms": p.last_ms,
            "error": p.error,
            "works": p.works,
            "bytes": p.bytes,
            "oldest_ms": p.oldest_ms,
        })
    }

    /// What has been wrong for a while.
    pub fn trouble(&self, now_ms: i64) -> Option<String> {
        let p = self.now();
        let long = p.failing_since_ms.is_some_and(|t| now_ms - t >= TOLD_MS);
        p.error.filter(|_| p.on && long)
    }
}

/// Runs until the process ends. `config` gives the settings of the moment.
pub fn run(config: impl Fn() -> Arc<Config>, state: &State, now_ms: fn() -> i64) {
    let mut copier: Option<Copier> = None;
    loop {
        let config = config();
        let Some(settings) = config.copies.clone() else {
            copier = None;
            state.change(|p| *p = Progress::default());
            std::thread::sleep(LOOK);
            continue;
        };
        if copier.as_ref().is_some_and(|c| c.settings != settings) {
            copier = None;
            state.change(|p| *p = Progress::default());
        }
        state.change(|p| p.on = true);
        let result = match &mut copier {
            Some(copier) => copier.step(&config, now_ms()),
            None => Copier::new(&config, settings, now_ms()).map(|new| {
                copier = Some(new);
                true
            }),
        };
        let wait = match &result {
            Ok(true) => Duration::ZERO,
            Ok(false) => LOOK,
            Err(_) => REST,
        };
        let before = state.now().error;
        match (&before, &result) {
            (None, Err(e)) => warn!("recordings are not copied: {e}"),
            (Some(_), Ok(_)) => info!("recordings are copied again"),
            _ => {}
        }
        state.change(|p| {
            if let Some(copier) = &copier {
                copier.tell(p);
            }
            p.error = result.err();
            p.failing_since_ms = match &p.error {
                Some(_) => p.failing_since_ms.or(Some(now_ms())),
                None => None,
            };
        });
        std::thread::sleep(wait);
    }
}

struct Copier {
    settings: Copies,
    place: Place,
    store: Store,
    /// Everything before has been copied.
    settled_ms: i64,
    /// On the way back to there: where it began, and how far it is.
    back: Option<(i64, i64)>,
    last_ms: Option<i64>,
    sum: (i64, Option<i64>),
    /// Files that could not be read, until everything has been looked at.
    unread: HashSet<(String, i64)>,
    /// There was no space for anything before.
    floor_ms: i64,
    /// Giving up old copies did not help, so somebody else fills the place.
    in_vain: bool,
}

fn database(e: rusqlite::Error) -> String {
    warn!("copies: {e}");
    "a database cannot be read".into()
}

fn place_of(camera: &str, start_ms: i64) -> String {
    // Names of cameras have only letters, digits, - and _.
    let path = index::path(&PathBuf::new(), camera, start_ms);
    path.to_string_lossy().into_owned()
}

impl Copier {
    /// Fails if nothing can be written there, so that a mistake shows at once.
    fn new(config: &Config, settings: Copies, now_ms: i64) -> Result<Self, String> {
        let place = Place::new(&settings);
        let note = format!(
            "Copies of recordings with events, made by {}.\n\
             To see them there again, put the directories of the cameras into the directory for recordings.\n",
            config::TITLE
        );
        let bytes = note.as_bytes();
        match place.put(NOTE, bytes.len() as u64, || Ok(bytes)) {
            // Space can be made.
            Ok(()) | Err(Trouble::Full) => {}
            Err(Trouble::Unread(e)) => return Err(e.to_string()),
            Err(Trouble::Place(text)) => return Err(text),
        }
        let mut store = Store::open(&config.storage.copies_db()).map_err(database)?;
        let settled_ms = store.begin(&settings.url, now_ms).map_err(database)?;
        let sum = store.sum().map_err(database)?;
        Ok(Self {
            settings,
            place,
            store,
            settled_ms,
            back: None,
            last_ms: None,
            sum,
            unread: HashSet::new(),
            floor_ms: i64::MIN,
            in_vain: false,
        })
    }

    fn tell(&self, p: &mut Progress) {
        p.last_ms = self.last_ms.or(p.last_ms);
        p.works = true;
        (p.bytes, p.oldest_ms) = self.sum;
    }

    /// One look. Returns whether there is more to do at once.
    fn step(&mut self, config: &Config, now_ms: i64) -> Result<bool, String> {
        let oldest_ms = now_ms - (self.settings.keep_days * DAY_MS as f64) as i64;
        let recent = (now_ms - RECENT_MS).max(oldest_ms);
        // Hardly anything from before somebody switched it on.
        let begun = self.settled_ms.max(oldest_ms).max(self.floor_ms);
        // Making new copies is more important than removing old ones.
        let more = self.copy(config, recent, now_ms)?
            || self.go_back(config, begun, now_ms)?
            || self.forget(oldest_ms)?;
        self.sum = self.store.sum().map_err(database)?;
        Ok(more)
    }

    /// Looks at what is older, one hour after the other, the latest first. After an
    /// outage of the other place that can be days.
    fn go_back(&mut self, config: &Config, begun_ms: i64, now_ms: i64) -> Result<bool, String> {
        let settled = now_ms - SETTLED_MS;
        let (top, reached) = match self.back {
            Some(back) => back,
            None if settled - begun_ms >= SETTLE_EVERY_MS => (settled, settled),
            None => return Ok(false),
        };
        let from = (reached - HOUR_MS).max(begun_ms).min(reached);
        if self.copy(config, from, reached)? {
            self.back = Some((top, reached));
            return Ok(true);
        }
        if from > begun_ms {
            self.back = Some((top, from));
            return Ok(true);
        }
        self.store.settle(top).map_err(database)?;
        self.settled_ms = top;
        self.back = None;
        self.unread.clear();
        Ok(false)
    }

    /// Copies some of what matters in this time. Returns whether some is left.
    fn copy(&mut self, config: &Config, from_ms: i64, to_ms: i64) -> Result<bool, String> {
        let wanted = self.wanted(config, from_ms, to_ms).map_err(database)?;
        let left = wanted.len() > AT_ONCE;
        for segment in wanted.into_iter().take(AT_ONCE) {
            self.send(config, &segment)?;
        }
        Ok(left)
    }

    /// Finished files with something in them that are not copied yet, the latest first.
    fn wanted(&self, config: &Config, from_ms: i64, to_ms: i64) -> index::Result<Vec<Segment>> {
        let storage = &config.storage;
        // Nothing may have been recorded, seen or marked until now.
        let from_ms = from_ms.max(self.floor_ms);
        let there = |path: &PathBuf| !matches!(path.try_exists(), Ok(false));
        if from_ms >= to_ms || !there(&storage.recorder_db()) {
            return Ok(Vec::new());
        }
        let index = Index::open_read_only(&storage.recorder_db())?;
        let events = there(&storage.events_db())
            .then(|| Events::open_read_only(&storage.events_db()))
            .transpose()?;
        let marked = there(&storage.bookmarks_db())
            .then(|| Bookmarks::open_read_only(&storage.bookmarks_db()))
            .transpose()?;
        let before = (storage.before_event_s * 1000.0) as i64;
        let after = (storage.after_event_s * 1000.0) as i64;
        let mut found = BTreeMap::new();
        for camera in index.cameras()? {
            let mut times = Vec::new();
            if let Some(events) = &events {
                let known = events.known(&camera, from_ms - after, to_ms + before)?;
                times.extend(known.events);
            }
            if let Some(marked) = &marked {
                times.extend(marked.times(&camera, from_ms - after, to_ms + before)?);
            }
            times.sort_unstable();
            let mut reached = from_ms;
            for (start, end) in times {
                let start = (start - before).max(reached);
                let end = (end + after).min(to_ms);
                if start >= end {
                    continue;
                }
                reached = end;
                for s in index.playable(&camera, start, end)? {
                    let key = (s.camera.clone(), s.start_ms);
                    if s.done && !self.unread.contains(&key) && !self.store.has(&key.0, key.1)? {
                        found.insert((s.start_ms, key.0), s);
                    }
                }
            }
        }
        Ok(found.into_values().rev().collect())
    }

    fn send(&mut self, config: &Config, segment: &Segment) -> Result<(), String> {
        let from = segment.path(&config.storage.recordings);
        let to = place_of(&segment.camera, segment.start_ms);
        let bytes = segment.bytes.max(0).unsigned_abs();
        let put = |place: &Place| place.put(&to, bytes, || File::open(&from));
        let mut result = put(&self.place);
        if matches!(result, Err(Trouble::Full)) && !self.in_vain {
            if !self.make_space(segment)? {
                return Ok(());
            }
            result = put(&self.place);
        }
        self.in_vain = matches!(result, Err(Trouble::Full));
        match result {
            Ok(()) => {
                let added = self
                    .store
                    .add(&segment.camera, segment.start_ms, segment.bytes);
                added.map_err(database)?;
                self.last_ms = self.last_ms.max(Some(segment.end_ms()));
                Ok(())
            }
            // It was deleted or got a better name in the meantime. The next look tells.
            Err(Trouble::Unread(e)) => {
                warn!("cannot copy {}: {e}", from.display());
                self.unread
                    .insert((segment.camera.clone(), segment.start_ms));
                Ok(())
            }
            Err(Trouble::Full) => Err("there is no space left".into()),
            Err(Trouble::Place(text)) => Err(text),
        }
    }

    /// The oldest copies give way, but not to something that is older. Returns whether
    /// it is worth another attempt.
    fn make_space(&mut self, segment: &Segment) -> Result<bool, String> {
        let old = self.store.oldest(segment.start_ms, MOST_GIVEN_UP);
        let mut old = old.map_err(database)?;
        if old.is_empty() {
            // Everything there is worth more, unless there is nothing.
            let any = self.store.sum().map_err(database)?.1.is_some();
            if any {
                self.floor_ms = self.floor_ms.max(segment.start_ms + 1);
            }
            return Ok(!any);
        }
        let mut bytes = 0;
        let enough = old.iter().position(|(_, _, b)| {
            bytes += b;
            bytes >= 2 * segment.bytes
        });
        let enough = enough.map_or(old.len(), |n| n + 1).max(REMOVED);
        old.truncate(enough);
        if let Some((_, start_ms, _)) = old.last() {
            self.floor_ms = self.floor_ms.max(start_ms + 1);
        }
        self.remove(&old)?;
        Ok(true)
    }

    fn forget(&self, before_ms: i64) -> Result<bool, String> {
        let old = self.store.oldest(before_ms, REMOVED as u32);
        let old = old.map_err(database)?;
        self.remove(&old)?;
        Ok(old.len() == REMOVED)
    }

    fn remove(&self, old: &[(String, i64, i64)]) -> Result<(), String> {
        for (camera, start_ms, _) in old {
            let path = place_of(camera, *start_ms);
            let result = self.place.remove(&path).and_then(|()| {
                let hour = start_ms.div_euclid(HOUR_MS) * HOUR_MS;
                self.store
                    .remove(camera, *start_ms)
                    .map_err(|e| Trouble::Place(database(e)))?;
                self.tidy(camera, &path, (hour, hour + HOUR_MS))?;
                let day = start_ms.div_euclid(DAY_MS) * DAY_MS;
                let directory = path.rsplit_once('/').map_or("", |(d, _)| d);
                self.tidy(camera, directory, (day, day + DAY_MS))
            });
            match result {
                Ok(()) => {}
                Err(Trouble::Place(text)) => return Err(text),
                Err(Trouble::Full) => return Err("there is no space left".into()),
                Err(Trouble::Unread(e)) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    /// Removes the directory of `path` if it was for this time and nothing is left.
    fn tidy(&self, camera: &str, path: &str, (from, to): (i64, i64)) -> Result<(), Trouble> {
        let any = self.store.any_between(camera, from, to);
        let any = any.map_err(|e| Trouble::Place(database(e)))?;
        match path.rsplit_once('/') {
            Some((directory, _)) if !any => self.place.remove_if_empty(directory),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
