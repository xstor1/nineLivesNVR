//! Passes the main stream of one camera to its writer.

use std::sync::Arc;

use config::Camera;
use index::State;
use receive::{
    Arrival, DAMAGED, Failure, FrameFormat, Receiver, Sink, VideoFrame, VideoParameters,
};
use tokio::sync::{Semaphore, mpsc};
use tracing::info;

use crate::shared::CameraState;
use crate::writer::{Frame, Message};
use media::mp4::StreamInfo;

/// Queue in front of the writer, about half a minute of a 4K camera.
pub const QUEUE_KB: usize = 32 << 10;
pub const QUEUE_FRAMES: usize = 4096;

pub struct Recording {
    pub camera: Camera,
    pub state: Arc<CameraState>,
    pub queue: mpsc::Sender<Message>,
    pub space: Arc<Semaphore>,
    /// Keyframes of this connection.
    pub keyframes: u32,
}

impl Recording {
    /// Runs until the writer goes away or the task is cancelled.
    pub async fn run(mut self) {
        let camera = self.camera.clone();
        let receiver = Receiver {
            name: &camera.name,
            stream: &camera.main,
            format: FrameFormat::MP4,
        };
        receiver.run(&mut self).await;
    }
}

impl Sink for Recording {
    fn connecting(&mut self) {
        self.keyframes = 0;
        self.state.enter(State::Connecting);
        self.state.update(|s| s.connections += 1);
    }

    fn incomplete(&mut self) {
        self.state
            .update(|s| s.error = Some("waiting for video parameters".into()));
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
                }))
            }
        };
        if let Some(info) = &info {
            info!(camera = %self.camera.name, "recording {} {}x{}", info.codec, info.width, info.height);
            self.state.update(|s| {
                s.error = None;
                s.codec.clone_from(&info.codec);
                s.width = i64::from(info.width);
                s.height = i64::from(info.height);
            });
            self.state.enter(State::Recording);
        }
        let lost_packets = frame.loss();
        let key = frame.is_random_access_point();
        self.keyframes = self.keyframes.saturating_add(u32::from(key));
        // The first one comes with the connection and proves nothing.
        let sound = self.keyframes > 1;
        let data = frame.into_data();
        let kilobytes = u32::try_from((data.len() / 1024 + 1).min(QUEUE_KB)).unwrap_or(1);
        let queued = 1024 * (QUEUE_KB - self.space.available_permits()) as u64;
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
