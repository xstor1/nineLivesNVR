//! Writes events to the database in a thread of its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use events::{Area, Change, Events};
use tracing::{error, info, warn};

use crate::queue::lock;
use crate::state::State;
use crate::thumbnail::{Raw, jpeg, scene};

/// Changes are collected for this long, so that the disk is not used for each.
const COLLECT: Duration = Duration::from_millis(100);
const STATUS_EVERY: Duration = Duration::from_secs(2);
/// Recordings are judged minutes later, so there is no hurry.
const SPANS_EVERY: Duration = Duration::from_secs(10);
const FORGET_EVERY: Duration = Duration::from_secs(60);
/// Deleted at once, so that new events do not wait long.
const FORGET_AT_ONCE: u32 = 500;
/// Memory for changes kept while the database does not work, hours of them.
const MOST_WAITING: usize = 64 << 20;
/// How often storing is tried again when the process ends.
const LAST_TRIES: u32 = 2;

/// What came out of one picture.
pub struct Message {
    pub changes: Vec<Change>,
    pub thumbnails: Vec<(i64, Area)>,
    /// Pictures for searching, without a place of the whole scene.
    pub sights: Vec<(i64, Option<Area>)>,
    /// The picture, if any of these are wanted.
    pub raw: Option<Raw>,
    /// When the picture was received from the camera.
    pub received: Option<Instant>,
}

/// Opens the database and returns the number for the next event. A damaged one is
/// put aside: events are worth less than going on.
pub fn open(path: &Path) -> Result<(Events, i64)> {
    // Damage often shows only when the tables are used.
    let ready = || {
        let events = Events::open(path)?;
        let unfinished = events.end_unfinished()?;
        if unfinished > 0 {
            info!("{unfinished} events were open when the analysis last stopped");
        }
        let next_id = events.next_id()?;
        Ok((events, next_id))
    };
    let error = match ready() {
        Ok(ready) => return Ok(ready),
        Err(e) => e,
    };
    if !index::Index::is_corrupt(&error) {
        return Err(error).with_context(|| format!("cannot open {}", path.display()));
    }
    let aside = path.with_extension("damaged");
    error!(
        "the database of events is damaged, it was moved to {}",
        aside.display()
    );
    std::fs::rename(path, &aside)?;
    for extension in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(path.with_extension(extension));
    }
    ready().with_context(|| format!("cannot create {}", path.display()))
}

fn size(change: &Change) -> usize {
    match change {
        Change::Thumbnail(_, jpeg) | Change::Picture(_, _, jpeg) | Change::Sight(_, _, jpeg) => {
            jpeg.len() + 64
        }
        _ => 256,
    }
}

/// How many of the oldest changes have to go so that the rest fits into `most` bytes.
fn excess(changes: &[Change], most: usize) -> usize {
    let mut bytes = 0;
    let fits = changes.iter().rev().take_while(|c| {
        bytes += size(c);
        bytes <= most
    });
    changes.len() - fits.count()
}

/// Makes the changes fit into `most` bytes and tells how many had to go. Pictures and ways
/// first: without its end an event would go on for ever, and a recording whose motion is not
/// known may be deleted too early.
fn make_room(waiting: &mut Vec<Change>, most: usize) -> usize {
    let all = waiting.len();
    let mut bytes: usize = waiting.iter().map(size).sum();
    waiting.retain(|change| {
        let needed = matches!(
            change,
            Change::Event(_) | Change::Inside(..) | Change::Span(_)
        );
        let stays = needed || bytes <= most;
        if !stays {
            bytes -= size(change);
        }
        stays
    });
    waiting.drain(..excess(waiting, most));
    all - waiting.len()
}

pub struct Store {
    pub path: PathBuf,
    pub events: Events,
    pub state: Arc<State>,
    /// Pictures for searching that may wait. None if nobody searches.
    pub most_pictures: u32,
    /// The same for the language model.
    pub most_sights: u32,
}

impl Store {
    /// Runs until all senders are gone.
    pub fn run(mut self, messages: &Receiver<Message>) {
        let mut waiting: Vec<Change> = Vec::new();
        let mut received: Vec<Instant> = Vec::new();
        let mut next_status = Instant::now();
        let mut next_forget = Instant::now();
        let mut next_spans = Instant::now();
        let mut failed = false;
        let mut tries_left = LAST_TRIES;
        loop {
            let mut next = messages.recv_timeout(Duration::from_millis(500));
            let until = Instant::now() + COLLECT;
            while let Ok(message) = next {
                self.take(message, &mut waiting, &mut received);
                next = messages.recv_timeout(until.saturating_duration_since(Instant::now()));
            }
            let ended = matches!(next, Err(RecvTimeoutError::Disconnected));
            if ended || Instant::now() >= next_spans {
                next_spans = Instant::now() + SPANS_EVERY;
                let spans = self.state.cameras.iter().flat_map(|c| c.spans());
                waiting.extend(spans.map(Change::Span));
                let movement = self.state.cameras.iter().flat_map(|c| c.movement());
                waiting.extend(movement.map(Change::Movement));
            }
            if !waiting.is_empty() {
                match self.events.apply(&waiting) {
                    Ok(()) => {
                        waiting.clear();
                        failed = false;
                        let mut status = lock(&self.state.analyzer);
                        for r in received.drain(..) {
                            status.stored.add(r.elapsed().as_secs_f64());
                        }
                    }
                    Err(e) => {
                        if !failed {
                            warn!("cannot store events, they are kept in memory: {e}");
                        }
                        failed = true;
                        received.clear();
                        let lost = make_room(&mut waiting, MOST_WAITING);
                        lock(&self.state.analyzer).lost_changes += lost as u64;
                        self.renew_if_damaged(&e);
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
            if ended && !waiting.is_empty() {
                if tries_left > 0 {
                    tries_left -= 1;
                    continue;
                }
                error!("{} changes of events could not be stored", waiting.len());
                lock(&self.state.analyzer).lost_changes += waiting.len() as u64;
            }
            if ended || Instant::now() >= next_status {
                next_status = Instant::now() + STATUS_EVERY;
                self.save_status(failed);
            }
            if ended {
                return;
            }
            if Instant::now() >= next_forget {
                next_forget = Instant::now() + FORGET_EVERY;
                let days = *lock(&self.state.keep_days);
                let before = receive::now_ms() - (days * 86_400_000.0) as i64;
                if let Err(e) = self.events.forget_spans_before(before) {
                    warn!("cannot delete old times of motion: {e}");
                }
                match self.events.forget_before(before, FORGET_AT_ONCE) {
                    // There may be more.
                    Ok(n) if n == FORGET_AT_ONCE as usize => next_forget = Instant::now(),
                    Ok(_) => {}
                    Err(e) => {
                        warn!("cannot delete old events: {e}");
                        self.renew_if_damaged(&e);
                    }
                }
                match self.events.limit_pictures(self.most_pictures) {
                    Ok(n) => lock(&self.state.analyzer).search.dropped += n as u64,
                    Err(e) => warn!("cannot limit pictures for searching: {e}"),
                }
                match self.events.limit_sights(self.most_sights) {
                    Ok(n) => lock(&self.state.analyzer).describe.dropped += n as u64,
                    Err(e) => warn!("cannot limit pictures for descriptions: {e}"),
                }
            }
        }
    }

    fn renew_if_damaged(&mut self, error: &events::Error) {
        if index::Index::is_corrupt(error) {
            match open(&self.path) {
                Ok((events, _)) => self.events = events,
                Err(e) => warn!("{e:#}"),
            }
        }
    }

    fn take(&self, m: Message, waiting: &mut Vec<Change>, received: &mut Vec<Instant>) {
        waiting.extend(m.changes);
        received.extend(m.received);
        let Some(raw) = m.raw else { return };
        for (event, area) in m.thumbnails {
            match jpeg(&raw, &area) {
                Ok(file) => waiting.push(Change::Thumbnail(event, file)),
                Err(e) => warn!("{e:#}"),
            }
        }
        let (search, describe) = (self.most_pictures > 0, self.most_sights > 0);
        for (event, area) in m.sights {
            if !search && !describe {
                break;
            }
            let file = area.map_or_else(|| scene(&raw), |area| jpeg(&raw, &area));
            match file {
                Ok(file) => {
                    let whole = area.is_none();
                    if describe {
                        waiting.push(Change::Sight(event, whole, file.clone()));
                    }
                    if search {
                        waiting.push(Change::Picture(event, whole, file));
                    }
                }
                Err(e) => warn!("{e:#}"),
            }
        }
    }

    fn save_status(&mut self, failed: bool) {
        let mut analyzer = lock(&self.state.analyzer).clone();
        analyzer.heartbeat_ms = receive::now_ms();
        analyzer.process = machine::Process::own();
        if failed {
            analyzer.error = Some("events cannot be stored".into());
        }
        let cameras = self.state.cameras.iter();
        let cameras: Vec<_> = cameras.map(|c| (c.name.clone(), c.get())).collect();
        if let Err(e) = self.events.save_status(&analyzer, &cameras)
            && !failed
        {
            warn!("cannot store the status: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::sync_channel;

    use super::*;

    fn kept() -> Arc<State> {
        let state = State::default();
        *lock(&state.keep_days) = 1.0;
        Arc::new(state)
    }

    fn point(event: i64, time_ms: i64) -> Change {
        let area = Area::default();
        Change::Point(
            event,
            events::Point {
                time_ms,
                area,
                score: 0.5,
            },
        )
    }

    #[test]
    fn everything_sent_is_stored_before_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        let store = Store {
            path: path.clone(),
            events: open(&path).unwrap().0,
            state: kept(),
            most_pictures: 2,
            most_sights: 2,
        };
        let (sender, receiver) = sync_channel(4);
        let thread = std::thread::spawn(move || store.run(&receiver));
        for i in 0..50 {
            let message = Message {
                changes: vec![point(1, i)],
                thumbnails: vec![],
                sights: vec![],
                raw: None,
                received: Some(Instant::now()),
            };
            sender.send(message).unwrap();
        }
        drop(sender);
        thread.join().unwrap();
        let events = Events::open_read_only(&path).unwrap();
        assert_eq!(events.points(1).unwrap().len(), 50);
        let (status, _) = events.status().unwrap();
        assert!(status.heartbeat_ms > 0);
        assert_eq!(status.stored.count(), 50);
    }

    #[test]
    fn pictures_wait_only_if_somebody_searches() {
        for (most_pictures, most_sights) in [(0, 0), (9, 0), (0, 9), (9, 9)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("events.db");
            let store = Store {
                path: path.clone(),
                events: open(&path).unwrap().0,
                state: kept(),
                most_pictures,
                most_sights,
            };
            let (sender, receiver) = sync_channel(4);
            let (width, height) = (64, 48);
            let message = Message {
                changes: vec![point(1, 1)],
                thumbnails: vec![(1, Area::default())],
                sights: vec![(1, Some(Area::default())), (1, None)],
                raw: Some(Raw {
                    width,
                    height,
                    colour: gpu::Colour::BT601,
                    stretch: 1.0,
                    data: vec![128; width * height * 3 / 2],
                }),
                received: None,
            };
            sender.send(message).unwrap();
            drop(sender);
            store.run(&receiver);
            let events = Events::open_read_only(&path).unwrap();
            let pictures = events.pictures(9).unwrap().len();
            assert_eq!(pictures, if most_pictures > 0 { 2 } else { 0 });
            assert_eq!(
                events.undescribed_count().unwrap(),
                u32::from(most_sights > 0)
            );
            assert!(events.thumbnail(1).unwrap().is_some());
        }
    }

    #[test]
    fn a_damaged_database_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        std::fs::write(&path, vec![7; 10_000]).unwrap();
        assert_eq!(open(&path).unwrap().1, 1);
        assert!(dir.path().join("events.damaged").exists());
    }

    /// Fills the database and then destroys the first page of every table. The list of
    /// tables stays, which is enough for opening it.
    fn damage_inside(path: &Path) {
        let (mut events, _) = open(path).unwrap();
        let points: Vec<_> = (0..5_000).map(|i| point(i / 100, i)).collect();
        events.apply(&points).unwrap();
        drop(events);
        let pages: Vec<usize> = {
            let conn = rusqlite::Connection::open(path).unwrap();
            let sql = "SELECT rootpage FROM sqlite_schema WHERE rootpage > 1";
            let mut pages = conn.prepare(sql).unwrap();
            let pages = pages.query_map([], |r| r.get::<_, i64>(0)).unwrap();
            pages.map(|p| p.unwrap() as usize).collect()
        };
        let mut file = std::fs::read(path).unwrap();
        for page in pages {
            file[(page - 1) * 4096..page * 4096].fill(7);
        }
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn damage_inside_the_database_does_not_stop_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        damage_inside(&path);
        assert!(Events::open(&path).is_ok());
        assert_eq!(open(&path).unwrap().1, 1);
        assert!(dir.path().join("events.damaged").exists());
    }

    #[test]
    fn a_database_damaged_while_running_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        damage_inside(&path);
        let store = Store {
            path: path.clone(),
            events: Events::open(&path).unwrap(),
            state: kept(),
            most_pictures: 2,
            most_sights: 2,
        };
        let (sender, receiver) = sync_channel(4);
        let message = Message {
            changes: vec![point(1, 5)],
            thumbnails: vec![],
            sights: vec![],
            raw: None,
            received: None,
        };
        sender.send(message).unwrap();
        drop(sender);
        store.run(&receiver);
        let events = Events::open_read_only(&path).unwrap();
        assert_eq!(events.points(1).unwrap().len(), 1);
    }

    #[test]
    fn the_oldest_changes_go_first_when_memory_is_full() {
        let picture = |n| Change::Thumbnail(n, vec![0; 936]);
        let changes = [picture(1), picture(2), picture(3)];
        assert_eq!(excess(&changes, 10_000), 0);
        assert_eq!(excess(&changes, 2_500), 1);
        assert_eq!(excess(&changes, 10), 3);
    }

    #[test]
    fn where_somebody_is_outlasts_pictures_when_memory_is_full() {
        let picture = |n| Change::Thumbnail(n, vec![0; 936]);
        let left = || Change::Inside(1, vec![]);
        let mut waiting = vec![
            left(),
            picture(1),
            point(1, 5),
            picture(2),
            left(),
            picture(3),
        ];
        assert_eq!(make_room(&mut waiting, 10_000), 0);
        assert_eq!(make_room(&mut waiting, 1_600), 3);
        let kept = |waiting: &[Change]| -> Vec<bool> {
            let inside = |c: &Change| matches!(c, Change::Inside(..));
            waiting.iter().map(inside).collect()
        };
        assert_eq!(kept(&waiting), [true, true, false]);
        // Motion decides how long a recording is kept.
        let moved = Change::Span(events::Span {
            camera: "cam".into(),
            motion: true,
            start_ms: 1000,
            end_ms: 2000,
        });
        let mut spans = vec![moved, picture(1)];
        assert_eq!(make_room(&mut spans, 500), 1);
        assert!(matches!(spans[..], [Change::Span(_)]));
        // If there is nothing else to leave out, the oldest go.
        assert_eq!(make_room(&mut waiting, 300), 2);
        assert_eq!(kept(&waiting), [true]);
    }
}
