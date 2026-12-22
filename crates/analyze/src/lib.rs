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
mod detect;
mod motion;
mod queue;
mod state;
mod store;
mod thumbnail;
mod track;

use std::sync::Arc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use config::{CameraDetect, Config};
use gpu::{Cuda, Kernels, Runtime};
use tokio::signal::unix::{SignalKind, signal};
use tracing::{debug, info, warn};

pub use crate::detect::{CardDetector, Detection, Detector};

use crate::camera::{Eye, Input, Job, Look};
use crate::queue::{Slate, lock};
use crate::state::{CameraState, State};
use crate::store::{Message, Store};
use crate::thumbnail::Raw;
use crate::track::{Tracker, Update};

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

fn thread<T: Send + 'static>(
    name: String,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<JoinHandle<T>> {
    std::thread::Builder::new()
        .name(name)
        .spawn(work)
        .context("cannot start a thread")
}

/// Analyses all cameras until the process is asked to stop.
pub async fn run(config: Config, every_picture: bool) -> Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let cameras: Vec<_> = config
        .cameras
        .iter()
        .filter_map(|c| Some((c.clone(), c.detect.clone()?)))
        .collect();
    let states = cameras
        .iter()
        .map(|(c, _)| Arc::new(CameraState::new(&c.name)));
    let state = Arc::new(State {
        cameras: states.collect(),
        ..State::default()
    });
    lock(&state.analyzer).started_ms = receive::now_ms();

    let events = store::open(&config.storage.events_db())?;
    let unfinished = events.end_unfinished()?;
    if unfinished > 0 {
        info!("{unfinished} events were open when the analysis last stopped");
    }
    let next_id = events.next_id()?;
    let (messages, incoming) = sync_channel(MESSAGES);
    let store = Store {
        events,
        state: state.clone(),
        keep_days: config.detect.keep_days,
    };
    let storing = thread("store".into(), move || store.run(&incoming))?;

    let slate = Arc::new(Slate::new(cameras.len()));
    let mut queues = Vec::new();
    let mut eyes = Vec::new();
    let mut inputs = tokio::task::JoinSet::new();
    let mut thinking = None;
    let result = if cameras.is_empty() {
        warn!("no camera has a substream to analyse");
        tokio::select! { _ = terminate.recv() => {}, _ = interrupt.recv() => {} }
        Ok(())
    } else {
        let prepared = prepare(&config, &state);
        match prepared {
            Err(e) => Err(e),
            Ok((cuda, kernels, detector)) => {
                let settings = cameras.iter().map(|(c, d)| (c.name.clone(), d.clone()));
                let mut mind = Mind {
                    detector,
                    trackers: trackers(settings),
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
                        _ = check.tick() => {
                            let ended = |t: &JoinHandle<_>| t.is_finished();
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
    if let Some(thinking) = thinking {
        match thinking.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                lock(&state.analyzer).error = Some(format!("{e:#}"));
                result = Err(e);
            }
            Err(_) => result = Err(anyhow!("the detection crashed")),
        }
    }
    for eye in eyes {
        let _ = eye.join();
    }
    // The last events are stored once nobody can send any more.
    drop(messages);
    let _ = storing.join();
    result
}

type Prepared = (Arc<Cuda>, Arc<Kernels>, CardDetector);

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
    Ok((cuda, kernels, detector))
}

fn trackers(cameras: impl Iterator<Item = (String, CameraDetect)>) -> Vec<Tracker> {
    cameras.map(|(name, d)| Tracker::new(&name, d)).collect()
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
                        let update = self.trackers[camera].finish();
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
        let detections = match self.detector.detect(&images) {
            Ok(detections) => detections,
            Err(e) => {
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
        if update.changes.is_empty() && update.thumbnails.is_empty() {
            return Ok(());
        }
        let raw = match look {
            Some(look) if !update.thumbnails.is_empty() => Some(Raw {
                width: look.image.width,
                height: look.image.height,
                colour: look.image.colour,
                stretch: look.stretch,
                data: look.image.download()?,
            }),
            _ => None,
        };
        let message = Message {
            changes: update.changes,
            thumbnails: update.thumbnails,
            raw,
            received: look.map(|l| l.received),
        };
        let sent = self.messages.send(message);
        sent.map_err(|_| anyhow!("events cannot be stored"))
    }
}
