//! What cameras notice themselves: a doorbell, a contact, a person. It becomes a marked
//! moment, as if another program had told it.
//!
//! Every camera has a thread of its own that waits for its answers. Nothing waits for
//! these threads, because a camera can take its time.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use config::{OWN_EVENT_SOURCE, OwnEvent, OwnEvents};
use events::{Bookmark, LONGEST_BOOKMARK_MS};
use onvif::{Device, Told};
use serde::Serialize;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::bookmarks::{self, AGAIN_MS};
use crate::{Shared, now_ms};

/// A camera that answers at once although it has nothing is not asked without a pause.
const PACE: Duration = Duration::from_millis(500);
/// Somebody may ring as soon as the camera is back.
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// Many cameras lock out a computer that tries a wrong login some times, and then it
/// cannot record either. A change of the settings is tried at once.
pub const REFUSED_WAIT: Duration = Duration::from_secs(3600);
const LONGEST_REFUSED_WAIT: Duration = Duration::from_secs(8 * 3600);
/// Some cameras repeat that something goes on, others never say that it ended. After
/// this time it is something new.
const FORGOTTEN_MS: i64 = 120_000;
/// Different things that one camera can tell about at the same time.
const MOST_SOURCES: usize = 64;
const MOST_WAITING: usize = 64;

/// How the listening goes, for the page.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Listening {
    /// The camera answers and will tell.
    pub on: bool,
    pub error: Option<String>,
    /// What it told last, and when.
    pub last: Option<(OwnEvent, i64)>,
}

#[derive(Default)]
pub struct Listeners(Mutex<BTreeMap<String, Listening>>);

impl Listeners {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Listening>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn of(&self, camera: &str) -> Listening {
        self.lock().get(camera).cloned().unwrap_or_default()
    }
}

/// What one camera has said so far, to know what is new.
#[derive(Default)]
struct Moments(HashMap<(OwnEvent, u64), Going>);

#[derive(Clone, Copy)]
struct Going {
    on: bool,
    /// Missing if it had begun before anybody listened.
    since_ms: Option<i64>,
    heard_ms: i64,
}

impl Moments {
    /// The times that are worth marking, one for each kind.
    fn hear(&mut self, told: &[Told], now: i64) -> BTreeMap<OwnEvent, (i64, i64)> {
        let mut found = BTreeMap::new();
        for told in told {
            let Some((start, end)) = self.one(told, now) else {
                continue;
            };
            let entry = found.entry(told.what).or_insert((start, end));
            *entry = (entry.0.min(start), entry.1.max(end));
        }
        found
    }

    fn one(&mut self, told: &Told, now: i64) -> Option<(i64, i64)> {
        let Some(on) = told.on else {
            return (!told.known).then_some((now, now));
        };
        let place = (told.what, told.source);
        let before = self.0.get(&place).copied();
        if before.is_none() && self.0.len() >= MOST_SOURCES {
            self.0.clear();
        }
        let mut next = Going {
            on,
            since_ms: None,
            heard_ms: now,
        };
        let news = match before {
            // This is how it was before anybody listened.
            None if told.known => None,
            None => on.then_some((now, now)),
            Some(b) if !b.on => on.then_some((now, now)),
            // It ended. If nobody knows when it began, there is nothing to mark.
            Some(b) if !on => b.since_ms.map(|since| (since, now)),
            Some(b) if told.known || now - b.heard_ms < FORGOTTEN_MS => {
                next.since_ms = b.since_ms;
                b.since_ms.map(|since| (since, now))
            }
            Some(_) => Some((now, now)),
        };
        if on && next.since_ms.is_none() {
            next.since_ms = news.map(|(start, _)| start);
        }
        self.0.insert(place, next);
        // Marks have a longest length.
        news.map(|(start, end)| (start, end.clamp(start, start + LONGEST_BOOKMARK_MS)))
    }
}

struct Thread {
    settings: OwnEvents,
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

impl Drop for Thread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// How long to leave a camera alone that did not answer as it should.
struct Patience {
    next: Duration,
    refused: Duration,
}

impl Patience {
    const NEW: Self = Self {
        next: FIRST_WAIT,
        refused: REFUSED_WAIT,
    };

    /// After it had worked for some time.
    fn after(&mut self, problem: &str, worked: Duration) -> Duration {
        if worked > LONGEST_WAIT {
            *self = Self::NEW;
            // The login was right until now. More often than that, the clock of the camera
            // was set, and with it the time that belongs to every login.
            if onvif::is_refusal(problem) {
                return FIRST_WAIT;
            }
        }
        let (wait, longest) = if onvif::is_refusal(problem) {
            (&mut self.refused, LONGEST_REFUSED_WAIT)
        } else {
            (&mut self.next, LONGEST_WAIT)
        };
        let now = *wait;
        *wait = (now * 2).min(longest);
        now
    }
}

struct Ear {
    app: Shared,
    camera: String,
    settings: OwnEvents,
    stop: Arc<AtomicBool>,
    marks: mpsc::Sender<Bookmark>,
    moments: Moments,
}

impl Ear {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn wait(&self, time: Duration) {
        let begun = Instant::now();
        while !self.stopped() && begun.elapsed() < time {
            std::thread::sleep(PACE);
        }
    }

    /// A thread that is on its way out says nothing about the one that came after it.
    fn state(&self, change: impl FnOnce(&mut Listening)) {
        let mut all = self.app.listeners.lock();
        if !self.stopped() {
            change(all.entry(self.camera.clone()).or_default());
        }
    }

    fn run(mut self) {
        let mut patience = Patience::NEW;
        while !self.stopped() {
            let begun = Instant::now();
            let Err(problem) = self.listen() else { return };
            if self.stopped() {
                return;
            }
            let was = self.app.listeners.of(&self.camera).error;
            if was.as_ref() != Some(&problem) {
                warn!(camera = %self.camera, "it does not tell what it notices: {problem}");
            }
            let wait = patience.after(&problem, begun.elapsed());
            self.state(|s| (s.on, s.error) = (false, Some(problem)));
            self.wait(wait);
        }
    }

    /// Ends without a problem only if it has to stop.
    fn listen(&mut self) -> Result<(), String> {
        let at = &self.settings.at;
        let mut listener = Device::open(&at.host, at.port, &at.credentials)?.listen()?;
        let mut first = true;
        while !self.stopped() {
            let told = listener.news()?;
            if first {
                info!(camera = %self.camera, "it tells what it notices");
                self.state(|s| (s.on, s.error) = (true, None));
                first = false;
            }
            if self.stopped() {
                break;
            }
            let wanted = |t: &&Told| self.settings.wanted.contains(&t.what);
            let told: Vec<_> = told.iter().filter(wanted).copied().collect();
            let now = now_ms();
            for (what, (start_ms, end_ms)) in self.moments.hear(&told, now) {
                self.state(|s| s.last = Some((what, now)));
                let mark = Bookmark {
                    id: 0,
                    camera: self.camera.clone(),
                    start_ms,
                    end_ms,
                    text: what.text().into(),
                    source: Some(OWN_EVENT_SOURCE.into()),
                };
                if self.marks.blocking_send(mark).is_err() {
                    return Ok(());
                }
            }
            std::thread::sleep(PACE);
        }
        Ok(())
    }
}

/// Listens to all cameras of which it is wanted, and marks what they tell.
pub async fn run(app: Shared) {
    let (sender, mut marks) = mpsc::channel::<Bookmark>(MOST_WAITING);
    let mut threads: HashMap<String, Thread> = HashMap::new();
    let mut every = tokio::time::interval(Duration::from_secs(1));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            Some(mark) = marks.recv() => {
                // What went wrong is in the log already.
                let _ = bookmarks::mark(&app, mark, AGAIN_MS, true).await;
                continue;
            }
            _ = every.tick() => {}
        }
        let config = app.config();
        let wanted = config.cameras.iter();
        let wanted: HashMap<_, _> = wanted
            .filter_map(|c| Some((c.name.as_str(), c.own_events.as_ref()?)))
            .collect();
        threads.retain(|name, t| {
            wanted.get(name.as_str()) == Some(&&t.settings) && !t.handle.is_finished()
        });
        (app.listeners.lock()).retain(|name, _| threads.contains_key(name));
        for (name, settings) in wanted {
            if threads.contains_key(name) {
                continue;
            }
            let stop = Arc::new(AtomicBool::new(false));
            let ear = Ear {
                app: app.clone(),
                camera: name.to_owned(),
                settings: settings.clone(),
                stop: stop.clone(),
                marks: sender.clone(),
                moments: Moments::default(),
            };
            let thread = std::thread::Builder::new().name("camera-events".into());
            match thread.spawn(move || ear.run()) {
                Ok(handle) => {
                    let thread = Thread {
                        settings: settings.clone(),
                        stop,
                        handle,
                    };
                    threads.insert(name.to_owned(), thread);
                }
                Err(e) => warn!(camera = %name, "nobody can listen to it: {e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOOR: OwnEvent = OwnEvent::Doorbell;

    fn told(on: impl Into<Option<bool>>, known: bool, source: u64) -> Told {
        Told {
            what: DOOR,
            on: on.into(),
            known,
            source,
        }
    }

    #[test]
    fn only_what_begins_while_somebody_listens_is_news() {
        let mut m = Moments::default();
        let mut hear = |t: Told, now: i64| m.hear(&[t], now).remove(&DOOR);
        assert_eq!(hear(told(false, true, 1), 0), None);
        assert_eq!(hear(told(true, false, 1), 1000), Some((1000, 1000)));
        assert_eq!(hear(told(false, false, 1), 4000), Some((1000, 4000)));
        assert_eq!(hear(told(false, false, 1), 5000), None);
        // This was on before. When it began, nobody knows.
        assert_eq!(hear(told(true, true, 2), 6000), None);
        assert_eq!(hear(told(false, false, 2), 7000), None);
        assert_eq!(hear(told(true, false, 2), 8000), Some((8000, 8000)));
        // Something without a length.
        assert_eq!(hear(told(None, false, 3), 9000), Some((9000, 9000)));
        assert_eq!(hear(told(None, true, 3), 9000), None);
    }

    #[test]
    fn what_happened_while_the_camera_was_away_is_news() {
        let mut m = Moments::default();
        let mut hear =
            |on: bool, known: bool, now: i64| m.hear(&[told(on, known, 1)], now).remove(&DOOR);
        assert_eq!(hear(false, true, 0), None);
        assert_eq!(hear(true, true, 1000), Some((1000, 1000)));
        assert_eq!(hear(false, true, 90_000), Some((1000, 90_000)));
    }

    #[test]
    fn a_camera_that_never_says_that_it_ended_is_heard_again() {
        let mut m = Moments::default();
        let mut hear = |now: i64| m.hear(&[told(true, false, 1)], now).remove(&DOOR);
        assert_eq!(hear(1000), Some((1000, 1000)));
        assert_eq!(hear(61_000), Some((1000, 61_000)));
        assert_eq!(hear(121_000), Some((1000, 121_000)));
        assert_eq!(hear(900_000), Some((900_000, 900_000)));
    }

    #[test]
    fn many_things_at_once_are_one_mark_and_have_limits() {
        let mut m = Moments::default();
        let all = [
            told(true, false, 1),
            told(false, false, 1),
            told(true, false, 2),
        ];
        assert_eq!(m.hear(&all, 1000), BTreeMap::from([(DOOR, (1000, 1000))]));
        let long = 3 * LONGEST_BOOKMARK_MS;
        let ended = m.hear(&[told(false, false, 2)], long);
        assert_eq!(ended[&DOOR], (1000, 1000 + LONGEST_BOOKMARK_MS));
        for source in 0..1000 {
            m.hear(&[told(true, false, source)], 1000);
        }
        assert!(m.0.len() <= MOST_SOURCES);
    }

    #[test]
    fn a_camera_that_refuses_the_login_is_left_alone() {
        let refused = Device::open("127.0.0.1", refusing(), &None).err().unwrap();
        let mut p = Patience::NEW;
        let mut after =
            |problem: &str, worked: u64| p.after(problem, Duration::from_secs(worked)).as_secs();
        // Some cameras lock out after five wrong ones, for the recording as well.
        assert_eq!([after(&refused, 0), after(&refused, 0)], [3600, 7200]);
        let away = "the camera does not answer";
        assert_eq!([after(away, 0), after(away, 0)], [5, 10]);
        for _ in 0..9 {
            after(away, 0);
            after(&refused, 0);
        }
        assert_eq!([after(away, 0), after(&refused, 0)], [60, 8 * 3600]);
        assert_eq!(after(away, 100), 5);
        // A login that was right is tried once more at once.
        assert_eq!([after(&refused, 100), after(&refused, 0)], [5, 3600]);
    }

    /// A camera that lets nobody in.
    fn refusing() -> u16 {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let no =
                    b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                stream.write_all(no).unwrap();
            }
        });
        port
    }
}
