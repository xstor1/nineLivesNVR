//! Passes the main stream of one camera to its writer.

use std::sync::Arc;

use config::Camera;
use index::State;
use receive::{
    Arrival, AudioFrame, AudioParameters, DAMAGED, Failure, FrameFormat, Receiver, Sink,
    VideoFrame, VideoParameters,
};
use tokio::sync::{Semaphore, mpsc};
use tracing::info;

use crate::shared::CameraState;
use crate::sound::Noise;
use crate::writer::{Frame, Message};
use media::mp4::{Sound, StreamInfo};

/// Queue in front of the writer, about half a minute of a 4K camera.
pub const QUEUE_KB: usize = 32 << 10;
pub const QUEUE_FRAMES: usize = 4096;

/// Which share of the queue is taken. It is full when one of its limits is reached.
fn share(kilobytes_left: usize, frames_left: usize, frames: usize) -> f64 {
    let taken = |left: usize, all: usize| 1.0 - left.min(all) as f64 / all.max(1) as f64;
    taken(kilobytes_left, QUEUE_KB).max(taken(frames_left, frames))
}

pub struct Recording {
    pub camera: Camera,
    pub state: Arc<CameraState>,
    pub queue: mpsc::Sender<Message>,
    pub space: Arc<Semaphore>,
    /// Keyframes of this connection.
    pub keyframes: u32,
    /// Packets left out since the last frame.
    pub broken: u16,
    /// What this connection says about its sound.
    pub sound: Option<Sound>,
}

impl Recording {
    /// Runs until the writer goes away or the task is cancelled.
    pub async fn run(mut self) {
        let camera = self.camera.clone();
        let receiver = Receiver {
            name: &camera.name,
            stream: &camera.main,
            format: FrameFormat::MP4,
            sound: camera.sound,
        };
        receiver.run(&mut self).await;
    }
}

impl Sink for Recording {
    fn connecting(&mut self) {
        self.keyframes = 0;
        self.broken = 0;
        self.sound = None;
        self.state.enter(State::Connecting);
        self.state.update(|s| s.connections += 1);
    }

    fn incomplete(&mut self) {
        self.state
            .update(|s| s.error = Some("waiting for video parameters".into()));
    }

    fn broken(&mut self) {
        self.broken = self.broken.saturating_add(1);
    }

    fn hears(&mut self, parameters: Option<&AudioParameters>) {
        self.sound = parameters.and_then(|p| {
            Some(Sound {
                entry: p.mp4_sample_entry().build().ok()?,
                codec: p.rfc6381_codec()?.to_owned(),
            })
        });
    }

    async fn sound(&mut self, frame: AudioFrame, picture: Option<i64>) -> Result<(), Failure> {
        let data = frame.data().to_vec();
        let kilobytes = u32::try_from((data.len() / 1024 + 1).min(QUEUE_KB)).unwrap_or(1);
        let space = self.space.clone().acquire_many_owned(kilobytes).await;
        let noise = Noise {
            pts: frame.timestamp().timestamp(),
            length: frame.frame_length().get(),
            rate: frame.timestamp().clock_rate().get(),
            picture,
            data,
            space: Some(space.map_err(|_| Failure::Stopped)?),
        };
        let sent = self.queue.send(Message::Sound(noise)).await;
        sent.map_err(|_| Failure::Stopped)
    }

    /// Waits while the queue is full. The camera is then no longer read, which
    /// is better than dropping frames that it would send again or buffer.
    async fn frame(
        &mut self,
        frame: VideoFrame,
        parameters: Option<&VideoParameters>,
    ) -> Result<(), Failure> {
        let arrival = Arrival::now(&frame);
        let info = match parameters {
            None => None,
            Some(p) => {
                let entry = p
                    .mp4_sample_entry()
                    .build()
                    .map_err(|e| Failure::Temporary(self.camera.main.redact(&e.to_string())))?;
                let (width, height) = p.pixel_dimensions();
                Some(Arc::new(StreamInfo {
                    entry,
                    codec: p.rfc6381_codec().to_owned(),
                    width: u16::try_from(width).unwrap_or(u16::MAX),
                    height: u16::try_from(height).unwrap_or(u16::MAX),
                    sound: self.sound.clone(),
                }))
            }
        };
        if let Some(info) = &info {
            // Some cameras repeat this all day.
            if self.keyframes == 0 {
                info!(camera = %self.camera.name, "recording {} {}x{}", info.codecs(), info.width, info.height);
            }
            self.state.update(|s| {
                s.error = None;
                s.codec = info.codecs();
                s.width = i64::from(info.width);
                s.height = i64::from(info.height);
            });
            self.state.enter(State::Recording);
        }
        let lost_packets = frame
            .loss()
            .saturating_add(std::mem::take(&mut self.broken));
        let key = frame.is_random_access_point();
        self.keyframes = self.keyframes.saturating_add(u32::from(key));
        // The first one comes with the connection and proves nothing.
        let sound = self.keyframes > 1;
        let data = frame.into_data();
        let kilobytes = u32::try_from((data.len() / 1024 + 1).min(QUEUE_KB)).unwrap_or(1);
        let left = self.space.available_permits();
        let queued = 1024 * (QUEUE_KB - left) as u64;
        let frames = self.queue.max_capacity();
        self.state.waits(share(left, self.queue.capacity(), frames));
        let space = self.space.clone().acquire_many_owned(kilobytes).await;
        self.state.update(|s| {
            s.frames += 1;
            s.lost_packets += u64::from(lost_packets);
            s.last_frame_ms = Some(arrival.wall_ms);
            s.queued_bytes = queued;
            s.damaged &= !sound;
        });
        let frame = Frame {
            arrival,
            key,
            lost_packets,
            data,
            info,
            space: Some(space.map_err(|_| Failure::Stopped)?),
        };
        let sent = self.queue.send(Message::Frame(frame)).await;
        sent.map_err(|_| Failure::Stopped)
    }

    async fn ended(&mut self, reason: Option<&str>) -> Result<(), Failure> {
        let sent = self.queue.send(Message::End).await;
        if reason == Some(DAMAGED) {
            // The camera is there and is connected to again at once.
            self.state.update(|s| s.damaged = true);
            self.state.enter(State::Connecting);
        } else if let Some(reason) = reason {
            self.state.update(|s| s.error = Some(reason.to_owned()));
            self.state.enter(State::Waiting);
        }
        sent.map_err(|_| Failure::Stopped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_is_as_full_as_its_tighter_limit() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(share(QUEUE_KB, 4096, 4096), 0.0));
        assert!(near(share(QUEUE_KB / 4, 4096, 4096), 0.75));
        // Many small pictures.
        assert!(near(share(QUEUE_KB / 2, 0, 4096), 1.0));
    }

    #[test]
    fn the_fullest_moment_is_kept_and_told_once() {
        let state = CameraState::new("a");
        state.waits(0.2);
        state.waits(0.5);
        state.waits(0.1);
        let status = state.get();
        assert_eq!(status.fullest, 0.5);
        assert!(status.fullest_ms > 0);
        assert_eq!(state.take_fullest(), 0.5);
        state.waits(0.1);
        assert_eq!(state.take_fullest(), 0.1);
        assert_eq!(state.get().fullest, 0.5);
        assert_eq!(state.get().fullest_ms, status.fullest_ms);
    }
}
