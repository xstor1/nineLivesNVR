//! Searching: turns pictures of events into vectors when there is time, and
//! questions from the web when somebody asks.
//!
//! None of it may disturb the detection. If the model is missing or broken,
//! only searching does not work.

use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use config::Config;
use events::Events;
use gpu::Runtime;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use search::{Eye, LONGEST_QUESTION, Reader};
use serde_json::json;
use tracing::{info, warn};

use crate::queue::lock;
use crate::state::State;

/// Pictures stored together.
const AT_ONCE: u32 = 8;
const IDLE: Duration = Duration::from_secs(1);
/// The web server asks at once, anything slower is broken.
const PATIENCE: Duration = Duration::from_secs(2);
/// The model for questions takes 350 MB, but only half a second to load. It is
/// forgotten when nobody has asked for this long.
const FORGET_AFTER: Duration = Duration::from_secs(300);

/// Images without the model for searching work as well.
pub fn wanted(search: &config::Search) -> bool {
    search.enabled && search.model.join("image.onnx").exists()
}

/// Both threads. They never end on their own.
pub struct Searching {
    stop: Arc<AtomicBool>,
    socket: PathBuf,
    pub threads: Vec<JoinHandle<Result<()>>>,
}

impl Searching {
    pub fn start(runtime: &Arc<Runtime>, config: &Config, state: &Arc<State>) -> Result<Self> {
        let mut this = Self {
            stop: Arc::default(),
            socket: config.storage.questions_socket(),
            threads: Vec::new(),
        };
        let folder = config.search.model.clone();
        if !wanted(&config.search) {
            info!("searching is off");
            return Ok(this);
        }
        let learner = Learner {
            path: config.storage.events_db(),
            state: state.clone(),
            stop: this.stop.clone(),
        };
        let listener = listen(&this.socket)?;
        let (images, texts) = (folder.clone(), folder);
        let (runtime_images, runtime_texts) = (runtime.clone(), runtime.clone());
        this.threads.push(crate::thread("learn".into(), move || {
            learner.keep(|| Eye::open(&runtime_images, &images))
        })?);
        let (state, stop) = (state.clone(), this.stop.clone());
        this.threads.push(crate::thread("answer".into(), move || {
            let open = || Reader::open(&runtime_texts, &texts);
            // Tried at once, so that a problem is known before somebody asks.
            let mut reader = match open() {
                Ok(reader) => Some(reader),
                Err(e) => {
                    trouble(&state, &e);
                    return Ok(());
                }
            };
            lock(&state.analyzer).search.ready = true;
            answer(&listener, &stop, FORGET_AFTER, |question| {
                let Some(question) = question else {
                    reader = None;
                    return Ok(Vec::new());
                };
                lock(&state.analyzer).search.questions += 1;
                let reader = match &mut reader {
                    Some(reader) => reader,
                    none => none.insert(open()?),
                };
                reader.read(question)
            });
            Ok(())
        })?);
        Ok(this)
    }

    /// Asks both threads to end.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // One of them waits for a question.
        let _ = UnixStream::connect(&self.socket);
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn trouble(state: &State, error: &anyhow::Error) {
    warn!("searching does not work: {error:#}");
    lock(&state.analyzer).search.error = Some(format!("{error:#}"));
}

/// Whether the file is still the one that was there at the beginning. The store
/// replaces a damaged database.
pub fn same_file(path: &Path) -> Result<impl Fn() -> Result<bool> + use<>> {
    let path = path.to_owned();
    let number = move || std::fs::metadata(&path).map(|m| m.ino());
    let first = number()?;
    Ok(move || Ok(number()? == first))
}

struct Learner {
    path: PathBuf,
    state: Arc<State>,
    stop: Arc<AtomicBool>,
}

impl Learner {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn sleep(&self, time: Duration) {
        let until = Instant::now() + time;
        while !self.stopping() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }

    fn keep(&self, load: impl Fn() -> Result<Eye>) -> Result<()> {
        let mut eye = match load() {
            Ok(eye) => eye,
            Err(e) => {
                trouble(&self.state, &e);
                return Ok(());
            }
        };
        info!("searching with {}", eye.name());
        let source = eye.source().to_owned();
        let mut look = |jpeg: &[u8]| eye.look(jpeg);
        // Problems with the database are temporary or are solved by the store.
        while !self.stopping() {
            if let Err(e) = self.learn(&source, &mut look) {
                warn!("cannot prepare events for searching: {e:#}");
                self.sleep(Duration::from_secs(10));
            }
        }
        Ok(())
    }

    /// Returns when the database was replaced or the process ends.
    fn learn(&self, source: &str, look: &mut impl FnMut(&[u8]) -> Result<Vec<f32>>) -> Result<()> {
        let same = same_file(&self.path)?;
        let mut events = Events::open(&self.path)?;
        if events.use_model(source)? {
            info!("events are prepared for searching with {source}");
        }
        while !self.stopping() && same()? {
            let pictures = events.pictures(AT_ONCE)?;
            lock(&self.state.analyzer).search.waiting = events.pictures_waiting()?;
            if pictures.is_empty() {
                self.sleep(IDLE);
                continue;
            }
            let mut done = Vec::new();
            for picture in pictures {
                if self.stopping() {
                    break;
                }
                let started = Instant::now();
                let vector = look(&picture.jpeg);
                let took = started.elapsed();
                {
                    let mut analyzer = lock(&self.state.analyzer);
                    let search = &mut analyzer.search;
                    search.seconds += took.as_secs_f64();
                    match &vector {
                        Ok(_) => search.understood += 1,
                        Err(_) => search.unreadable += 1,
                    }
                }
                done.push((picture, vector.ok()));
                // At most half of one processor thread, however much waits.
                self.sleep(took);
            }
            events.understood(&done)?;
        }
        Ok(())
    }
}

/// Only processes of the same user can open it.
fn listen(path: &Path) -> Result<UnixListener> {
    // Left over after a crash. The lock file ensures that nobody uses it.
    let _ = std::fs::remove_file(path);
    let listener =
        UnixListener::bind(path).with_context(|| format!("cannot listen on {}", path.display()))?;
    let owner = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    std::fs::set_permissions(path, owner)?;
    Ok(listener)
}

/// Whether somebody connects in time. Errors are left to accepting.
fn asked(listener: &UnixListener, within: Duration) -> bool {
    let Ok(within) = Timespec::try_from(within) else {
        return true;
    };
    let mut waiting = [PollFd::new(listener, PollFlags::IN)];
    !matches!(poll(&mut waiting, Some(&within)), Ok(0))
}

/// One question at a time: text up to the end of the stream, then JSON back.
/// `read` gets nothing when nobody has asked for the time `quiet`.
fn answer(
    listener: &UnixListener,
    stop: &AtomicBool,
    quiet: Duration,
    mut read: impl FnMut(Option<&str>) -> Result<Vec<f32>>,
) {
    let one =
        |stream: &mut UnixStream, read: &mut dyn FnMut(Option<&str>) -> Result<_>| -> Result<()> {
            stream.set_read_timeout(Some(PATIENCE))?;
            stream.set_write_timeout(Some(PATIENCE))?;
            let mut question = String::new();
            // A letter has four bytes at most.
            let most = 4 * LONGEST_QUESTION as u64;
            (&mut *stream).take(most).read_to_string(&mut question)?;
            let answer: Result<Vec<f32>> = read(Some(&question));
            let answer = match answer {
                Ok(vector) => json!({ "vector": vector }),
                Err(e) => json!({ "error": format!("{e:#}") }),
            };
            stream.write_all(answer.to_string().as_bytes())?;
            Ok(())
        };
    loop {
        if !asked(listener, quiet)
            && let Err(e) = read(None)
        {
            warn!("{e:#}");
        }
        let stream = listener.accept();
        if stop.load(Ordering::Relaxed) {
            return;
        }
        // The question itself is private and stays out of the log.
        match stream {
            Ok((mut stream, _)) => {
                if let Err(e) = one(&mut stream, &mut read) {
                    warn!("cannot answer a question: {e}");
                }
            }
            Err(e) => {
                warn!("cannot take a question: {e}");
                std::thread::sleep(IDLE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Shutdown;

    use events::{Area, Change, Event, Filter};

    use super::*;

    fn event(id: i64) -> Change {
        Change::Event(Event {
            id,
            camera: "gate".into(),
            object: config::Object::Car,
            start_ms: 1,
            last_ms: 2,
            end_ms: None,
            score: 0.9,
            best_ms: 1,
            area: Area::default(),
            zones: vec![],
            description: None,
            recognised: events::Recognised::default(),
        })
    }

    fn waits_for(condition: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(Instant::now() < until, "it did not happen");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn pictures_become_vectors_even_in_a_replaced_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        let fill = || {
            let mut events = Events::open(&path).unwrap();
            let picture = |byte| Change::Picture(1, false, vec![byte]);
            events
                .apply(&[event(1), picture(3), picture(0), picture(4)])
                .unwrap();
        };
        fill();
        let state: Arc<State> = Arc::default();
        let learner = Learner {
            path: path.clone(),
            state: state.clone(),
            stop: Arc::default(),
        };
        let stop = learner.stop.clone();
        let thread = std::thread::spawn(move || {
            // An empty picture stands for one that cannot be read.
            let mut look = |jpeg: &[u8]| match jpeg {
                [0] => Err(anyhow::anyhow!("broken")),
                _ => Ok(vec![1.0, 0.0]),
            };
            while !learner.stopping() {
                learner.learn("model", &mut look).unwrap();
            }
        });
        let understood = || lock(&state.analyzer).search.understood;
        waits_for(|| understood() == 2);
        for name in ["events.db", "events.db-wal", "events.db-shm"] {
            let _ = std::fs::rename(
                dir.path().join(name),
                dir.path().join(format!("old-{name}")),
            );
        }
        fill();
        waits_for(|| understood() == 4);
        assert_eq!(lock(&state.analyzer).search.unreadable, 2);
        stop.store(true, Ordering::Relaxed);
        thread.join().unwrap();
        let events = Events::open(&path).unwrap();
        assert_eq!(events.pictures_waiting().unwrap(), 0);
        let filter = Filter {
            limit: 5,
            ..Filter::default()
        };
        assert_eq!(events.find(&filter, &[1.0, 0.0]).unwrap().len(), 1);
    }

    #[test]
    fn questions_are_answered_until_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("q.sock");
        // As after a crash.
        drop(listen(&socket).unwrap());
        let listener = listen(&socket).unwrap();
        let searching = Searching {
            stop: Arc::default(),
            socket: socket.clone(),
            threads: vec![],
        };
        let stop = searching.stop.clone();
        let thread = std::thread::spawn(move || {
            let mut rests = 0;
            answer(&listener, &stop, Duration::from_millis(50), |question| {
                let Some(question) = question else {
                    rests += 1;
                    return Ok(vec![]);
                };
                if question == "rests" {
                    return Ok(vec![rests as f32]);
                }
                anyhow::ensure!(!question.is_empty(), "empty");
                Ok(vec![question.chars().count() as f32])
            });
        });
        let ask = |question: &[u8]| {
            let mut stream = UnixStream::connect(&socket).unwrap();
            stream.write_all(question).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            answer
        };
        assert_eq!(ask("café".as_bytes()), r#"{"vector":[4.0]}"#);
        assert_eq!(ask(b""), r#"{"error":"empty"}"#);
        assert_eq!(ask(&[0xff, 0xfe]), "", "not a text");
        assert_eq!(ask(b"cat"), r#"{"vector":[3.0]}"#);
        let rests = || -> serde_json::Value { serde_json::from_str(&ask(b"rests")).unwrap() };
        let before = rests()["vector"][0].as_f64().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let after = rests()["vector"][0].as_f64().unwrap();
        assert_eq!(after, before + 1.0, "it rests once, not again and again");
        searching.stop();
        thread.join().unwrap();
        assert!(!socket.exists());
    }
}
