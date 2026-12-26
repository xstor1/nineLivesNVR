//! Finds objects in the substreams of cameras and stores events.
//!
//! ```text
//! camera ─ receive ─ queue ─ decode, choose, measure motion ─┐ one thread per camera
//! camera ─ receive ─ queue ─ decode, choose, measure motion ─┼─ newest picture of each
//! camera ─ …                                                ─┘        │
//!            detect in batches, follow objects (one thread) ──────────┘
//!                          │
//!            store events and thumbnails (one thread)
//! ```
//!
//! Pictures stay on the graphics card from decoding to detection. Only the few
//! that become thumbnails are copied to the computer.

mod assign;
mod camera;
mod card;
mod describe;
mod detect;
mod known;
mod learn;
mod motion;
mod pace;
mod pictures;
mod queue;
mod sharp;
mod state;
mod store;
mod thumbnail;
mod track;
mod view;

use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use config::{Camera, CameraDetect, Config, Watch};
use gpu::{Cuda, Kernels, Runtime};
use tokio::signal::unix::{SignalKind, signal};
use tracing::{debug, error, info, warn};

pub use crate::detect::{CardDetector, Detection, Detector};

use crate::camera::{Eye, Input, Job, Look};
use crate::describe::Describer;
use crate::known::Observer;
use crate::learn::Searching;
use crate::pictures::Pictures;
use crate::queue::{Slate, lock};
use crate::sharp::Recording;
use crate::state::{CameraState, State};
use crate::store::{Message, Store};
use crate::thumbnail::Raw;
use crate::track::{Tracker, Update};
use crate::view::Watcher;

/// Pictures the model looks at together. On an RTX 2060 Super more are not faster
/// and need more memory.
const BATCH: usize = 4;
/// How long the first picture waits for others.
const LINGER: Duration = Duration::from_millis(15);
/// Results of pictures waiting to be stored. If the database is slower, the
/// analysis waits and cameras drop pictures.
const MESSAGES: usize = 256;
/// After this many failures in a row only a new process can help.
const MOST_FAILURES: u32 = 10;
/// The card is given up if one call takes longer. Usual are a few milliseconds.
const STUCK: Duration = Duration::from_secs(30);
/// Loading the model takes seconds, more on a busy computer.
const PREPARE: Duration = Duration::from_secs(180);
/// Until something that crashed begins again.
const AGAIN: Duration = Duration::from_secs(60);
/// After a change of cameras, others may follow.
const SETTLED: Duration = Duration::from_secs(3);
/// Time for threads to end, less than Docker allows.
const END: Duration = Duration::from_secs(8);

fn thread<T: Send + 'static>(
    name: String,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<JoinHandle<T>> {
    std::thread::Builder::new()
        .name(name)
        .spawn(work)
        .context("cannot start a thread")
}

/// Work without which the detection goes on. If it crashes, `broke` tells about it
/// and it begins again after a while.
fn steady(
    name: &str,
    stop: &AtomicBool,
    pause: Duration,
    mut work: impl FnMut() -> Result<()>,
    broke: impl Fn(String),
) -> Result<()> {
    loop {
        // Whatever it left behind is only its own, or behind a lock.
        match catch_unwind(AssertUnwindSafe(&mut work)) {
            Ok(result) => return result,
            Err(_) => {
                error!("{name} crashed, it starts again soon");
                broke(format!("{name} crashed and starts again soon"));
            }
        }
        let until = Instant::now() + pause;
        while Instant::now() < until {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Waits for a thread, but not for ever.
fn ends<T>(thread: &JoinHandle<T>, until: Instant) -> bool {
    while !thread.is_finished() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// What the analysis cannot change while it runs.
#[derive(Clone, PartialEq)]
struct Needs {
    cameras: Vec<(Camera, CameraDetect)>,
    search: bool,
    describe: Option<config::Describe>,
    recognise: config::Recognise,
}

impl Needs {
    fn new(config: &Config) -> Self {
        Self {
            cameras: watched(&config.cameras),
            search: config.search.enabled,
            describe: config.describe.clone(),
            recognise: config.recognise.clone(),
        }
    }
}

/// What the analysis has to know about cameras.
fn watched(cameras: &[Camera]) -> Vec<(Camera, CameraDetect)> {
    let detected = cameras.iter().filter_map(|c| Some((c, c.detect.clone()?)));
    let plain = |c: &Camera| Camera {
        title: String::new(),
        groups: Vec::new(),
        keep: config::KeepRules::default(),
        own_events: None,
        ..c.clone()
    };
    detected.map(|(c, d)| (plain(c), d)).collect()
}

/// Waits until somebody changed what concerns the analysis.
async fn changes(mut watch: Watch, running: Needs, state: Arc<State>) {
    let mut needs = running.clone();
    let mut since = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        match watch.changed() {
            Some(Ok(new)) => {
                *lock(&state.keep_days) = new.event_days();
                (needs, since) = (Needs::new(&new), Instant::now());
            }
            Some(Err(e)) => error!("the settings stay as they were, {e}"),
            None => {}
        }
        if needs != running && since.elapsed() >= SETTLED {
            return;
        }
    }
}

/// Analyses all cameras until the process is asked to stop or they change.
/// Whatever runs it has to start it again then, as Docker does.
pub async fn run(config: Config, watch: Watch, every_picture: bool) -> Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let cameras = watched(&config.cameras);
    let states = cameras
        .iter()
        .map(|(c, _)| Arc::new(CameraState::new(&c.name)));
    let state = Arc::new(State {
        cameras: states.collect(),
        keep_days: config.event_days().into(),
        ..State::default()
    });
    let changes = changes(watch, Needs::new(&config), state.clone());
    tokio::pin!(changes);
    lock(&state.analyzer).started_ms = receive::now_ms();

    // Two of them would give the same numbers to different events.
    let data = &config.storage.data;
    std::fs::create_dir_all(data).with_context(|| format!("cannot create {}", data.display()))?;
    let lock_file = File::create(data.join("analyze.lock")).context("cannot create a lock file")?;
    ensure!(
        lock_file.try_lock().is_ok(),
        "another analysis already uses {}",
        data.display()
    );

    let path = config.storage.events_db();
    let (events, next_id) = store::open(&path)?;
    let (messages, incoming) = sync_channel(MESSAGES);
    let store = Store {
        path,
        events,
        state: state.clone(),
        most_pictures: if learn::wanted(&config.search) {
            events::MOST_PICTURES
        } else {
            0
        },
        most_sights: if config.describe.is_some() {
            events::MOST_SIGHTS
        } else {
            0
        },
    };
    let storing = thread("store".into(), move || store.run(&incoming))?;
    let watched = state.clone();
    // Nobody waits for its end.
    thread("card".into(), move || {
        if let Err(e) = card::watch(&watched) {
            warn!("the graphics card does not tell how busy it is: {e:#}");
        }
    })?;

    let slate = Arc::new(Slate::new(cameras.len()));
    let mut queues = Vec::new();
    let mut eyes = Vec::new();
    let mut inputs = tokio::task::JoinSet::new();
    let mut thinking = None;
    let mut searching = None;
    let mut pictures = None;
    let mut gives_up = false;
    let ending: Arc<AtomicBool> = Arc::default();
    let result = if cameras.is_empty() {
        warn!("no camera has a substream to analyse");
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
            () = &mut changes => info!("the settings changed, starting again"),
        }
        Ok(())
    } else {
        let work = {
            let (config, state) = (config.clone(), state.clone());
            move || prepare(&config, &state)
        };
        let work = tokio::task::spawn_blocking(work);
        match tokio::time::timeout(PREPARE, work).await {
            Err(_) => {
                gives_up = true;
                Err(anyhow!("the graphics card does not answer"))
            }
            Ok(Err(e)) => Err(anyhow!("the preparation crashed: {e}")),
            Ok(Ok(Err(e))) => Err(e),
            Ok(Ok(Ok((cuda, kernels, detector, runtime)))) => {
                searching = match Searching::start(&runtime, &config, &state) {
                    Ok(searching) => Some(searching),
                    Err(e) => {
                        warn!("searching does not work: {e:#}");
                        lock(&state.analyzer).search.error = Some(format!("{e:#}"));
                        None
                    }
                };
                let recording = Arc::new(recording(&config, &cuda));
                let socket = config.storage.pictures_socket();
                match Pictures::start(socket, state.clone(), recording.clone()) {
                    Ok(started) => pictures = Some(started),
                    Err(e) => warn!("nobody can ask for pictures: {e:#}"),
                }
                if let Some(settings) = &config.describe {
                    let describer = Describer {
                        path: config.storage.events_db(),
                        state: state.clone(),
                        stop: ending.clone(),
                        settings: settings.clone(),
                        recording: Some(recording.clone()),
                        doing: AtomicI64::new(0),
                    };
                    // Nobody waits for its end.
                    let (state, stop) = (state.clone(), ending.clone());
                    let broke = move |e| lock(&state.analyzer).describe.error = Some(e);
                    thread("describe".into(), move || {
                        steady("describing", &stop, AGAIN, || describer.run(), broke)
                    })?;
                }
                // Similar events are part of searching.
                let figures = learn::wanted(&config.search)
                    && recognise::Figures::exist(&config.recognise.model);
                if config.recognise.plates || config.recognise.faces || figures {
                    let observer = Observer {
                        path: config.storage.events_db(),
                        known: config.storage.known_db(),
                        state: state.clone(),
                        stop: ending.clone(),
                        settings: config.recognise.clone(),
                        cameras: cameras
                            .iter()
                            .filter(|(_, d)| d.recognise)
                            .map(|(c, _)| c.name.clone())
                            .collect(),
                        recording: recording.clone(),
                        doing: AtomicI64::new(0),
                        figures,
                        figuring: AtomicI64::new(0),
                    };
                    let runtime = runtime.clone();
                    // Nobody waits for its end.
                    let (state, stop) = (state.clone(), ending.clone());
                    let broke = move |e| lock(&state.analyzer).recognise.error = Some(e);
                    thread("recognise".into(), move || {
                        let work = || observer.run(&runtime);
                        steady("recognising", &stop, AGAIN, work, broke)
                    })?;
                }
                let still = cameras.iter().filter(|(c, _)| c.watches_view());
                let still: Vec<_> = still.map(|(c, _)| c.name.clone()).collect();
                let mut watcher = Watcher::new(&config.storage.views(), &state, &still);
                let stop = ending.clone();
                // Nobody waits for its end.
                thread("views".into(), move || {
                    let work = || {
                        watcher.run(&stop);
                        Ok(())
                    };
                    steady("watching the views", &stop, AGAIN, work, |_| ())
                })?;
                let settings = cameras.iter().map(|(c, d)| (c.name.clone(), d.clone()));
                let mut mind = Mind {
                    trackers: trackers(settings, detector.min_score),
                    detector,
                    state: state.clone(),
                    messages: messages.clone(),
                    next_id,
                    failures: 0,
                };
                let jobs = slate.clone();
                thinking = Some(thread("detect".into(), move || mind.run(&jobs))?);
                for (number, (camera, settings)) in cameras.into_iter().enumerate() {
                    let queue = camera::queue();
                    let eye = Eye {
                        number,
                        settings,
                        state: state.cameras[number].clone(),
                        queue: queue.clone(),
                        slate: slate.clone(),
                        cuda: cuda.clone(),
                        kernels: kernels.clone(),
                        recorder_db: config.storage.recorder_db(),
                        always: every_picture,
                    };
                    eyes.push(thread(format!("eye {}", camera.name), move || eye.run())?);
                    let input = Input::new(camera, state.cameras[number].clone(), queue.clone());
                    inputs.spawn(input.run());
                    queues.push(queue);
                }
                let mut check = tokio::time::interval(Duration::from_millis(500));
                loop {
                    tokio::select! {
                        _ = terminate.recv() => break Ok(()),
                        _ = interrupt.recv() => break Ok(()),
                        () = &mut changes => {
                            info!("the settings changed, starting again");
                            break Ok(());
                        }
                        ended = inputs.join_next() => {
                            break Err(anyhow!("receiving stopped unexpectedly: {ended:?}"));
                        }
                        _ = check.tick() => {
                            if state.stuck(STUCK) {
                                gives_up = true;
                                break Err(anyhow!("the graphics card does not answer"));
                            }
                            let ended = |t: &JoinHandle<_>| t.is_finished();
                            if searching.as_ref().is_some_and(|s| s.threads.iter().any(ended)) {
                                let mut analyzer = lock(&state.analyzer);
                                analyzer.search.error.get_or_insert_with(|| {
                                    error!("a part of searching stopped working");
                                    "a part of it stopped working".into()
                                });
                            }
                            if thinking.as_ref().is_some_and(JoinHandle::is_finished)
                                || eyes.iter().any(ended)
                                || storing.is_finished()
                            {
                                break Err(anyhow!("a part of the analysis stopped working"));
                            }
                        }
                    }
                }
            }
        }
    };

    if let Err(e) = &result {
        lock(&state.analyzer).error = Some(format!("{e:#}"));
    } else {
        info!("stopping");
    }
    inputs.shutdown().await;
    queues.iter().for_each(|q| q.close());
    slate.close();
    let mut result = result;
    let until = Instant::now() + if gives_up { Duration::ZERO } else { END };
    let mut threads: Vec<_> = eyes.into_iter().chain(thinking).collect();
    ending.store(true, Ordering::Relaxed);
    if let Some(mut searching) = searching {
        searching.stop();
        threads.append(&mut searching.threads);
    }
    if let Some(pictures) = pictures {
        pictures.stop();
        threads.push(pictures.thread);
    }
    for thread in threads {
        if !ends(&thread, until) {
            gives_up = true;
            continue;
        }
        match thread.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                lock(&state.analyzer).error = Some(format!("{e:#}"));
                result = Err(e);
            }
            Err(_) => result = Err(anyhow!("a thread of the analysis crashed")),
        }
    }
    // The last events are stored once nobody can send any more. A thread that
    // hangs still could, then there is time for what was sent before.
    drop(messages);
    let time = if gives_up { END / 2 } else { 2 * END };
    gives_up |= !ends(&storing, Instant::now() + time);
    if let Err(e) = &result {
        error!("{e:#}");
    }
    if gives_up {
        error!("a part of the analysis does not end, giving up");
    }
    // Everything is stored. An ordinary end would take the libraries of the card
    // apart while threads that nobody waits for still use them, and hang.
    gpu::exit_now(i32::from(gives_up || result.is_err()));
}

fn recording(config: &Config, cuda: &Arc<Cuda>) -> Recording {
    let storage = &config.storage;
    Recording::new(
        cuda.clone(),
        storage.recorder_db(),
        storage.recordings.clone(),
    )
}

type Prepared = (Arc<Cuda>, Arc<Kernels>, CardDetector, Arc<Runtime>);

fn prepare(config: &Config, state: &State) -> Result<Prepared> {
    let started = Instant::now();
    let cuda = Cuda::open(0)?;
    lock(&state.analyzer).card = cuda.name();
    let kernels = Arc::new(Kernels::load(&cuda)?);
    let runtime = Runtime::load(&config.detect.runtime)?;
    let detector = CardDetector::load(&cuda, &kernels, &runtime, &config.detect.model, BATCH)?;
    lock(&state.analyzer).model.clone_from(&detector.name);
    info!(
        "{} is ready on {} after {:.1} s",
        detector.name,
        cuda.name(),
        started.elapsed().as_secs_f32()
    );
    Ok((cuda, kernels, detector, Arc::new(runtime)))
}

fn trackers(cameras: impl Iterator<Item = (String, CameraDetect)>, min_score: f32) -> Vec<Tracker> {
    let settings = cameras.map(|(name, mut d)| {
        for score in d.objects.values_mut() {
            score.get_or_insert(min_score);
        }
        Tracker::new(&name, d)
    });
    settings.collect()
}

/// Looks at pictures and follows what is in them.
struct Mind<D> {
    detector: D,
    trackers: Vec<Tracker>,
    state: Arc<State>,
    messages: SyncSender<Message>,
    next_id: i64,
    failures: u32,
}

impl<D: Detector> Mind<D> {
    fn run(&mut self, slate: &Slate<Job>) -> Result<()> {
        loop {
            let jobs = slate.take(self.detector.batch(), LINGER);
            if jobs.is_empty() {
                break;
            }
            let mut looks = Vec::new();
            for (camera, job) in jobs {
                match job {
                    Job::Look(look) => looks.push((camera, look)),
                    Job::Lost => {
                        let update = self.trackers[camera].lost();
                        self.state.cameras[camera].follow(false);
                        self.send(update, None)?;
                    }
                }
            }
            if !looks.is_empty() {
                self.look(&looks)?;
            }
        }
        for camera in 0..self.trackers.len() {
            let update = self.trackers[camera].finish();
            self.send(update, None)?;
        }
        Ok(())
    }

    fn look(&mut self, looks: &[(usize, Look)]) -> Result<()> {
        let images: Vec<_> = looks.iter().map(|(_, l)| &l.image).collect();
        let started = Instant::now();
        let busy = self.state.busy.start();
        let detections = self.detector.detect(&images);
        drop(busy);
        let detections = match detections {
            Ok(detections) => detections,
            Err(e) => {
                for (camera, _) in looks {
                    self.state.cameras[*camera].update(|s| s.dropped_error += 1);
                }
                self.failures += 1;
                if self.failures >= MOST_FAILURES {
                    return Err(e.context("the detection keeps failing"));
                }
                warn!("detection failed: {e:#}");
                std::thread::sleep(Duration::from_millis(100));
                return Ok(());
            }
        };
        self.failures = 0;
        debug!(
            pictures = looks.len(),
            ms = started.elapsed().as_millis() as u64,
            waited_ms = (started - looks[0].1.received).as_millis() as u64,
            "looked"
        );
        {
            let mut status = lock(&self.state.analyzer);
            status.inferences += looks.len() as u64;
            status.batches += 1;
            status.inference.add(started.elapsed().as_secs_f64());
        }
        if detections.len() != looks.len() {
            bail!("the model returned another number of pictures");
        }
        for ((camera, look), detections) in looks.iter().zip(detections) {
            let next_id = &mut self.next_id;
            let mut new_id = || {
                *next_id += 1;
                *next_id - 1
            };
            let tracker = &mut self.trackers[*camera];
            let update = tracker.update(look.taken, &detections, &mut new_id);
            let state = &self.state.cameras[*camera];
            state.follow(tracker.wants_look(look.taken.mono_ms));
            state.update(|s| {
                s.detected += 1;
                s.events += u64::from(update.started);
            });
            self.send(update, Some(look))?;
        }
        Ok(())
    }

    fn send(&self, update: Update, look: Option<&Look>) -> Result<()> {
        let pictures = !update.thumbnails.is_empty() || !update.sights.is_empty();
        if update.changes.is_empty() && !pictures {
            return Ok(());
        }
        let raw = match look {
            Some(look) if pictures => {
                let _busy = self.state.busy.start();
                Some(Raw::of(&look.image, look.stretch)?)
            }
            _ => None,
        };
        let message = Message {
            changes: update.changes,
            thumbnails: update.thumbnails,
            sights: update.sights,
            raw,
            received: look.map(|l| l.received),
        };
        let sent = self.messages.send(message);
        sent.map_err(|_| anyhow!("events cannot be stored"))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    #[test]
    fn what_crashed_begins_again_and_is_told() {
        let (runs, told) = (Cell::new(0), RefCell::new(Vec::new()));
        let stop = AtomicBool::new(false);
        let work = || {
            runs.set(runs.get() + 1);
            assert!(runs.get() > 2, "a crash");
            Ok(())
        };
        let broke = |e| told.borrow_mut().push(e);
        steady("counting", &stop, Duration::ZERO, work, broke).unwrap();
        assert_eq!((runs.get(), told.borrow().len()), (3, 2));
        assert!(told.borrow()[0].starts_with("counting crashed"));
        // Nobody waits for it at the end.
        stop.store(true, Ordering::Relaxed);
        let crash = || panic!("a crash");
        steady("counting", &stop, Duration::from_secs(60), crash, |_| ()).unwrap();
    }
}
