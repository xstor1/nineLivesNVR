//! From the substream of one camera to pictures worth looking at.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use config::{Camera, CameraDetect};
use events::{DetectState, Places};
use gpu::{Codec, Cuda, Decoder, Image, Kernels, Motion, Pool};
use receive::{
    Arrival, Failure, FrameFormat, Receiver, Sink, Timeline, VideoFrame, VideoParameters,
};
use tracing::{info, warn};

use crate::motion::{Gate, Verdict};
use crate::queue::{FrameQueue, Item, Pace, Slate};
use crate::state::CameraState;
use crate::thumbnail::Raw;
use crate::track::Taken;

/// About five seconds of video; more would only be late.
const QUEUE_FRAMES: usize = 128;
const QUEUE_BYTES: usize = 8 << 20;
/// Pictures of one camera on the card: being compared, waiting, at the model.
const PICTURES: usize = 4;
/// How quickly the background takes over what stays.
const BACKGROUND_S: f32 = 2.0;
/// Pictures are looked at for this long after motion.
const AFTER_MOTION: Duration = Duration::from_secs(1);
/// ... and at least this often, in case something is there without moving.
const AT_LEAST_EVERY: Duration = Duration::from_secs(10);
/// Pause between questions to the recorder's database.
const ASK_AGAIN: Duration = Duration::from_secs(10);
/// How often recorded time is compared with the clock.
const CORRECT_EVERY_MS: i64 = 10_000;

pub struct Packet {
    data: Vec<u8>,
    key: bool,
    codec: Codec,
    arrival: Arrival,
    received: Instant,
}

/// A picture for the model, or the news that the camera is gone.
pub enum Job {
    Look(Look),
    Lost,
}

pub struct Look {
    pub image: Image,
    pub taken: Taken,
    pub received: Instant,
    pub stretch: f32,
}

/// Passes frames from the network to the decoder.
pub struct Input {
    pub camera: Camera,
    pub state: Arc<CameraState>,
    pub queue: Arc<FrameQueue<Packet>>,
    codec: Option<Codec>,
}

pub fn queue() -> Arc<FrameQueue<Packet>> {
    Arc::new(FrameQueue::new(QUEUE_FRAMES, QUEUE_BYTES))
}

impl Input {
    pub fn new(camera: Camera, state: Arc<CameraState>, queue: Arc<FrameQueue<Packet>>) -> Self {
        Self {
            camera,
            state,
            queue,
            codec: None,
        }
    }

    pub async fn run(mut self) {
        let camera = self.camera.clone();
        let Some(stream) = &camera.sub else { return };
        let receiver = Receiver {
            name: &camera.name,
            stream,
            format: FrameFormat::SIMPLE,
            sound: false,
        };
        receiver.run(&mut self).await;
    }
}

impl Sink for Input {
    fn connecting(&mut self) {
        self.state.update(|s| {
            s.state = DetectState::Connecting;
            s.connections += 1;
        });
    }

    async fn frame(
        &mut self,
        frame: VideoFrame,
        parameters: Option<&VideoParameters>,
    ) -> Result<(), Failure> {
        let (arrival, received) = (Arrival::now(&frame), Instant::now());
        if let Some(p) = parameters {
            let codec = p.rfc6381_codec();
            self.codec = Some(if codec.starts_with("avc") {
                Codec::H264
            } else {
                Codec::H265
            });
            let (width, height) = p.pixel_dimensions();
            info!(camera = %self.camera.name, "analysing {codec} {width}x{height}");
            self.state.update(|s| {
                s.state = DetectState::Running;
                s.error = None;
                (s.width, s.height) = (i64::from(width), i64::from(height));
            });
        }
        let Some(codec) = self.codec else {
            return Ok(());
        };
        let key = frame.is_random_access_point();
        let data = frame.into_data();
        let bytes = data.len();
        let packet = Packet {
            data,
            key,
            codec,
            arrival,
            received,
        };
        let dropped = self.queue.push(packet, bytes, key);
        self.state.update(|s| {
            s.received += 1;
            s.dropped_queue += dropped;
        });
        Ok(())
    }

    async fn ended(&mut self, reason: Option<&str>) -> Result<(), Failure> {
        self.queue.interrupt();
        if let Some(reason) = reason {
            self.state.update(|s| {
                s.state = DetectState::Waiting;
                s.error = Some(reason.to_owned());
            });
        }
        Ok(())
    }
}

/// Time of one uninterrupted run of frames.
struct Clock {
    timeline: Timeline,
    /// Clock that nobody sets, at media time zero.
    zero_ms: i64,
    correct_at_ms: i64,
}

impl Clock {
    fn start(at: Arrival) -> Self {
        Self {
            timeline: Timeline::start(at),
            zero_ms: at.mono_ms,
            correct_at_ms: at.mono_ms + CORRECT_EVERY_MS,
        }
    }

    /// When a frame was taken. `None` if a clock jumped, then a new run begins.
    fn taken(&mut self, at: Arrival) -> Option<Taken> {
        if self.timeline.broken_by(at) {
            return None;
        }
        let (_, display) = self.timeline.add(at);
        if let Some(late) = self.timeline.late_start() {
            self.timeline.move_back(late);
        }
        if at.mono_ms >= self.correct_at_ms {
            self.correct_at_ms = at.mono_ms + CORRECT_EVERY_MS;
            if !self.timeline.correct() {
                return None;
            }
        }
        Some(Taken {
            wall_ms: self.timeline.wall_ms(display),
            mono_ms: self.zero_ms + receive::to_ms(display),
        })
    }
}

/// Decodes frames and chooses pictures. Runs in a thread of its own.
pub struct Eye {
    pub number: usize,
    pub settings: CameraDetect,
    pub state: Arc<CameraState>,
    pub queue: Arc<FrameQueue<Packet>>,
    pub slate: Arc<Slate<Job>>,
    pub cuda: Arc<Cuda>,
    pub kernels: Arc<Kernels>,
    /// Database of the recorder, which knows the shape of the main stream.
    pub recorder_db: PathBuf,
    /// Look at every chosen picture, for measuring.
    pub always: bool,
}

struct Watch {
    motion: Motion,
    gate: Gate,
    /// Not known before the recorder has seen the camera.
    stretch: Option<f32>,
    ask_again: Instant,
}

impl Eye {
    /// Ends when the queue is closed, or with an error if the card is lost.
    pub fn run(self) -> Result<()> {
        let mut decoder: Option<(Codec, Decoder)> = None;
        let pool = Pool::new(&self.cuda, PICTURES);
        let mut clock: Option<Clock> = None;
        let mut frames: VecDeque<(i64, Taken, Instant)> = VecDeque::new();
        let mut watch = None;
        let (mut last_motion, mut last_look): (Option<Instant>, Option<Instant>) = (None, None);
        let mut needs_key = false;
        let mut problem = String::new();
        while let Some(item) = self.queue.pop() {
            let _busy = self.state.busy.start();
            let packet = match item {
                Item::Frame(packet) => packet,
                Item::Gap => {
                    clock = None;
                    frames.clear();
                    if let Some((_, d)) = &mut decoder {
                        let before = d.counters();
                        let result = d.interrupted();
                        self.count(before, d.counters(), 0);
                        if result.is_err() {
                            decoder = None;
                        }
                    }
                    self.slate_put(Job::Lost);
                    continue;
                }
            };
            if needs_key && !packet.key {
                self.state.update(|s| s.dropped_error += 1);
                continue;
            }
            needs_key = false;
            let taken = clock.as_mut().and_then(|c| c.taken(packet.arrival));
            let taken = taken.unwrap_or_else(|| {
                let fresh = clock.insert(Clock::start(packet.arrival));
                fresh.taken(packet.arrival).unwrap_or(Taken {
                    wall_ms: packet.arrival.wall_ms,
                    mono_ms: packet.arrival.mono_ms,
                })
            });
            if frames.len() == 32 {
                frames.pop_front();
            }
            frames.push_back((packet.arrival.pts, taken, packet.received));

            // Lost if something fails: this frame, or the pictures that came out.
            let mut lost = 1;
            let result = self
                .decode(&packet, &mut decoder, &pool)
                .and_then(|pictures| {
                    lost = pictures.len() as u64;
                    for picture in pictures {
                        let Some(at) = frames.iter().position(|f| f.0 == picture.timestamp) else {
                            continue;
                        };
                        let (_, taken, received) = frames[at];
                        let (verdict, places) = self.watch(&picture.image, &mut watch)?;
                        let now = Instant::now();
                        self.state.watched(taken.wall_ms, verdict != Verdict::Quiet);
                        self.state.moved(taken.wall_ms, places);
                        if verdict != Verdict::Quiet {
                            last_motion = Some(now);
                            self.state.update(|s| s.motion_ms = receive::now_ms());
                        }
                        let stretch = watch.as_ref().and_then(|w: &Watch| w.stretch);
                        let stretch = stretch.unwrap_or(1.0);
                        if let Some(asked) = self.state.asked() {
                            // Whoever asked may have given up.
                            let _ = asked.try_send(Raw::of(&picture.image, stretch)?);
                        }
                        let within = |since: Option<Instant>, time| {
                            since.is_some_and(|s: Instant| now - s < time)
                        };
                        let look = self.always
                            || self.state.follows()
                            || within(last_motion, AFTER_MOTION)
                            || !within(last_look, AT_LEAST_EVERY);
                        if look {
                            last_look = Some(now);
                            self.slate_put(Job::Look(Look {
                                image: picture.image,
                                taken,
                                received,
                                stretch,
                            }));
                        } else {
                            self.state.update(|s| s.quiet += 1);
                        }
                        lost -= 1;
                    }
                    Ok(())
                });
            if lost > 0 {
                self.state.update(|s| s.dropped_error += lost);
            }
            if let Err(e) = result {
                // Without a working card every camera fails for ever. Only a new
                // process can get a new connection to it.
                let card = self.cuda.finish();
                card.with_context(|| format!("the graphics card stopped working: {e:#}"))?;
                // The stream continues when a new group of frames begins.
                (decoder, needs_key) = (None, true);
                let text = format!("{e:#}");
                if text != problem {
                    warn!(camera = %self.state.name, "{text}");
                    problem.clone_from(&text);
                }
                self.state.update(|s| s.error = Some(text));
                // Events must not stay open while nobody is looking.
                self.slate_put(Job::Lost);
            } else if !problem.is_empty() && packet.key {
                problem.clear();
                self.state.update(|s| s.error = None);
            }
        }
        Ok(())
    }

    fn count(&self, before: gpu::Counters, after: gpu::Counters, pictures: usize) {
        self.state.update(|s| {
            s.decoded += after.decoded - before.decoded;
            s.damaged += after.damaged - before.damaged;
            s.dropped_memory += after.dropped - before.dropped;
            s.selected += pictures as u64 + after.dropped - before.dropped;
        });
    }

    fn slate_put(&self, job: Job) {
        if let Some(Job::Look(_)) = self.slate.put(self.number, job) {
            self.state.update(|s| s.dropped_late += 1);
        }
    }

    fn decode(
        &self,
        packet: &Packet,
        decoder: &mut Option<(Codec, Decoder)>,
        pool: &Pool,
    ) -> Result<Vec<gpu::Picture>> {
        if decoder
            .as_ref()
            .is_some_and(|(codec, _)| *codec != packet.codec)
        {
            *decoder = None;
        }
        let (_, decoder) = match decoder {
            Some(d) => d,
            None => {
                let mut pace = Pace::new(self.settings.fps, index::TICKS_PER_S);
                let wanted = move |time| pace.wants(time);
                let new = Decoder::new(&self.cuda, packet.codec, pool.clone(), wanted)?;
                decoder.insert((packet.codec, new))
            }
        };
        let before = decoder.counters();
        let result = decoder.push(&packet.data, packet.arrival.pts);
        let pictures = result.as_ref().map_or(0, Vec::len);
        self.count(before, decoder.counters(), pictures);
        result
    }

    fn watch(&self, image: &Image, watch: &mut Option<Watch>) -> Result<(Verdict, Places)> {
        let size = (image.width, image.height);
        let watch = match watch {
            Some(w) if w.motion.size() == size => w,
            _ => watch.insert(Watch {
                motion: Motion::new(&self.cuda, size.0, size.1)?,
                gate: Gate::new(size.0, size.1, &self.settings.masks),
                stretch: None,
                ask_again: Instant::now(),
            }),
        };
        if watch.stretch.is_none() && Instant::now() >= watch.ask_again {
            watch.ask_again = Instant::now() + ASK_AGAIN;
            watch.stretch = self.stretch(size);
        }
        let follow = 1.0 / (self.settings.fps * BACKGROUND_S).max(1.0);
        let threshold = self.settings.motion_threshold;
        let cells = watch
            .motion
            .update(&self.kernels, image, follow, threshold)?;
        let verdict = watch.gate.judge(&cells);
        if verdict == Verdict::Light {
            watch.motion.forget();
            self.state.update(|s| s.light_changes += 1);
        }
        // A change of light is everywhere, so it tells nothing about a place.
        let places = match verdict {
            Verdict::Motion => watch.gate.places(&cells),
            Verdict::Quiet | Verdict::Light => Places::default(),
        };
        Ok((verdict, places))
    }

    /// How much the substream is squeezed compared with the recorded stream.
    fn stretch(&self, (width, height): (usize, usize)) -> Option<f32> {
        let main = index::Index::open_read_only(&self.recorder_db)
            .and_then(|i| i.camera_status(&self.state.name))
            .ok()
            .flatten()
            .filter(|s| s.width > 0 && s.height > 0);
        main.map(|s| {
            let shown = s.width as f32 / s.height as f32;
            (shown / (width as f32 / height as f32)).clamp(0.5, 2.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_follows_the_camera_and_survives_jumps() {
        let at = |pts_ms: i64, ms: i64| Arrival {
            pts: pts_ms * 90,
            wall_ms: 1_000_000 + ms,
            mono_ms: ms,
        };
        let mut clock = Clock::start(at(500, 100));
        let taken = clock.taken(at(500, 100)).unwrap();
        assert_eq!((taken.wall_ms, taken.mono_ms), (1_000_100, 100));
        // A delay on the network does not change when the picture was taken.
        let taken = clock.taken(at(700, 450)).unwrap();
        assert_eq!((taken.wall_ms, taken.mono_ms), (1_000_300, 300));
        // The camera starts counting from zero.
        assert_eq!(clock.taken(at(-50_000, 700)), None);
    }
}
