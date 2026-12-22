//! Writes events to the database in a thread of its own.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use events::{Area, Change, Events};
use tracing::{error, warn};

use crate::queue::lock;
use crate::state::State;
use crate::thumbnail::{Raw, jpeg};

/// Changes are collected for this long, so that the disk is not used for each.
const COLLECT: Duration = Duration::from_millis(100);
const STATUS_EVERY: Duration = Duration::from_secs(2);
const FORGET_EVERY: Duration = Duration::from_secs(60);
/// Deleted at once, so that new events do not wait long.
const FORGET_AT_ONCE: u32 = 500;
/// Changes kept while the database does not work, more than an hour of them.
const MOST_WAITING: usize = 100_000;

/// What came out of one picture.
pub struct Message {
    pub changes: Vec<Change>,
    pub thumbnails: Vec<(i64, Area)>,
    /// The picture, if there are thumbnails.
    pub raw: Option<Raw>,
    /// When the picture was received from the camera.
    pub received: Option<Instant>,
}

/// Opens the database. A damaged one is put aside: events are worth less than
/// going on.
pub fn open(path: &Path) -> Result<Events> {
    let error = match Events::open(path) {
        Ok(events) => return Ok(events),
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
    Events::open(path).with_context(|| format!("cannot create {}", path.display()))
}

pub struct Store {
    pub events: Events,
    pub state: Arc<State>,
    pub keep_days: f64,
}

impl Store {
    /// Runs until all senders are gone.
    pub fn run(mut self, messages: &Receiver<Message>) {
        let mut waiting: Vec<Change> = Vec::new();
        let mut received: Vec<Instant> = Vec::new();
        let mut next_status = Instant::now();
        let mut next_forget = Instant::now();
        let mut failed = false;
        loop {
            let mut next = messages.recv_timeout(Duration::from_millis(500));
            let until = Instant::now() + COLLECT;
            while let Ok(message) = next {
                self.take(message, &mut waiting, &mut received);
                next = messages.recv_timeout(until.saturating_duration_since(Instant::now()));
            }
            let ended = matches!(next, Err(RecvTimeoutError::Disconnected));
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
                        let excess = waiting.len().saturating_sub(MOST_WAITING);
                        waiting.drain(..excess);
                        lock(&self.state.analyzer).lost_changes += excess as u64;
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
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
                let before = receive::now_ms() - (self.keep_days * 86_400_000.0) as i64;
                match self.events.forget_before(before, FORGET_AT_ONCE) {
                    // There may be more.
                    Ok(n) if n == FORGET_AT_ONCE as usize => next_forget = Instant::now(),
                    Ok(_) => {}
                    Err(e) => warn!("cannot delete old events: {e}"),
                }
            }
        }
    }

    fn take(&self, m: Message, waiting: &mut Vec<Change>, received: &mut Vec<Instant>) {
        if m.changes.is_empty() && m.thumbnails.is_empty() {
            return;
        }
        waiting.extend(m.changes);
        received.extend(m.received);
        let Some(raw) = m.raw else { return };
        for (event, area) in m.thumbnails {
            match jpeg(&raw, &area) {
                Ok(file) => waiting.push(Change::Thumbnail(event, file)),
                Err(e) => warn!("{e:#}"),
            }
        }
    }

    fn save_status(&mut self, failed: bool) {
        let mut analyzer = lock(&self.state.analyzer).clone();
        analyzer.heartbeat_ms = receive::now_ms();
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
            events: open(&path).unwrap(),
            state: Arc::default(),
            keep_days: 1.0,
        };
        let (sender, receiver) = sync_channel(4);
        let thread = std::thread::spawn(move || store.run(&receiver));
        for i in 0..50 {
            let message = Message {
                changes: vec![point(1, i)],
                thumbnails: vec![],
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
    fn a_damaged_database_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        std::fs::write(&path, vec![7; 10_000]).unwrap();
        assert_eq!(open(&path).unwrap().next_id().unwrap(), 1);
        assert!(dir.path().join("events.damaged").exists());
    }
}
