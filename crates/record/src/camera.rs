//! Receives the main stream of one camera and connects again when it fails.

use std::sync::Arc;
use std::time::Duration;

use config::{Camera, Stream};
use futures::StreamExt;
use index::State;
use retina::client::{
    Credentials, Described, InitialTimestampPolicy, PlayOptions, Session, SessionGroup,
    SessionOptions, SetupOptions, TcpTransportOptions, Transport, UdpTransportOptions,
};
use retina::codec::{CodecItem, FrameFormat, ParametersRef, VideoFrame};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::{sleep, timeout};
use tracing::{info, warn};

use crate::mp4::StreamInfo;
use crate::shared::{CameraState, mono_ms, now_ms};
use crate::timeline::Arrival;
use crate::writer::{Frame, Message};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest time without a frame before the connection counts as dead.
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// A camera has to be recorded again within 30 s after it comes back, so the
/// pause plus the time to connect must stay well below that.
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
/// Trying often does not help when the camera has to be set up differently.
const PAUSE_IF_UNSUPPORTED: Duration = Duration::from_secs(60);
/// Repeated failures are logged once per this many attempts, about hourly.
const LOG_EVERY: u32 = 360;
/// After running this long a connection counts as good and pauses are short again.
const GOOD_CONNECTION: Duration = Duration::from_secs(30);
/// Queue in front of the writer, about half a minute of a 4K camera.
pub const QUEUE_KB: usize = 32 << 10;
pub const QUEUE_FRAMES: usize = 4096;

/// Growing pause between attempts to connect.
#[derive(Debug)]
struct Pause(Duration);

impl Pause {
    const SHORTEST: Duration = Duration::from_secs(1);

    fn next(&mut self) -> Duration {
        let now = self.0;
        self.0 = (now * 2).min(LONGEST_PAUSE);
        now
    }
    fn reset(&mut self) {
        self.0 = Self::SHORTEST;
    }
}

/// Why a connection ended, in words for the owner of the camera.
#[derive(Debug)]
enum Failure {
    /// Worth trying again soon.
    Temporary(String),
    Unsupported(String),
    /// The writer is gone; the process is shutting down.
    Stopped,
}

fn explain(stream: &Stream, error: &retina::Error) -> Failure {
    let text = match error.status_code() {
        Some(401 | 403) => "the camera refused the login, check username and password".into(),
        Some(404) => "the camera does not know this stream, check the address".into(),
        Some(453 | 503) => "the camera has no capacity for another connection".into(),
        // The first line says what happened, the rest is for packet captures.
        _ => {
            let message = error.to_string();
            stream.redact(message.lines().next().unwrap_or_default())
        }
    };
    Failure::Temporary(text)
}

/// The video track to record, or why there is none.
fn choose(tracks: &[(&str, &str)]) -> Result<usize, String> {
    let video: Vec<_> = tracks
        .iter()
        .enumerate()
        .filter(|(_, (media, _))| *media == "video")
        .collect();
    if let Some((i, _)) = video
        .iter()
        .find(|(_, (_, encoding))| matches!(*encoding, "h264" | "h265"))
    {
        return Ok(*i);
    }
    Err(match video.first() {
        Some((_, (_, encoding))) => format!(
            "the camera sends {}, which is not supported; set its main stream to H.264 or H.265",
            encoding.to_ascii_uppercase()
        ),
        None => "the camera offers no video in this stream".into(),
    })
}

pub struct Receiver {
    pub camera: Camera,
    pub state: Arc<CameraState>,
    pub queue: mpsc::Sender<Message>,
    pub space: Arc<Semaphore>,
}

impl Receiver {
    /// Runs until the writer goes away or the task is cancelled.
    pub async fn run(self) {
        let name = &self.camera.name;
        let mut pause = Pause(Pause::SHORTEST);
        let mut last_failure = String::new();
        let mut failures = 0u32;
        let sessions = Arc::new(SessionGroup::default().named(name.clone()));
        loop {
            self.state.enter(State::Connecting);
            self.state.update(|s| s.connections += 1);
            let started = tokio::time::Instant::now();
            // Some servers keep sending over UDP until an old session expires.
            let old = sessions.stale_sessions();
            if old.num_sessions > 0 {
                let _ = timeout(Duration::from_secs(5), sessions.await_stale_sessions(&old)).await;
            }
            let failure = self.receive(&sessions).await;
            if self.queue.send(Message::End).await.is_err() {
                return;
            }
            let (text, wait) = match failure {
                Failure::Stopped => return,
                Failure::Unsupported(text) => (text, PAUSE_IF_UNSUPPORTED),
                Failure::Temporary(text) => {
                    if started.elapsed() >= GOOD_CONNECTION {
                        pause.reset();
                    }
                    (text, pause.next())
                }
            };
            // A camera may be off for weeks; the log should survive that.
            failures = if last_failure == text {
                failures + 1
            } else {
                1
            };
            if failures == 1 || failures.is_multiple_of(LOG_EVERY) {
                warn!(camera = %name, "{text}; attempt {failures}, next in {} s", wait.as_secs());
            }
            last_failure.clone_from(&text);
            self.state.update(|s| s.error = Some(text));
            self.state.enter(State::Waiting);
            sleep(wait).await;
        }
    }

    async fn connect(
        &self,
        sessions: &Arc<SessionGroup>,
    ) -> Result<(retina::client::Demuxed, usize), Failure> {
        let stream = &self.camera.main;
        let explain = |e: retina::Error| explain(stream, &e);
        let credentials = stream
            .credentials
            .as_ref()
            .map(|(user, password)| Credentials {
                username: user.clone(),
                password: password.reveal().to_owned(),
            });
        let options = SessionOptions::default()
            .creds(credentials)
            .session_group(sessions.clone())
            .user_agent(config::APP_NAME.to_owned());
        let mut session: Session<Described> = Session::describe(stream.url.clone(), options)
            .await
            .map_err(explain)?;
        let tracks: Vec<_> = session
            .streams()
            .iter()
            .map(|s| (s.media(), s.encoding_name()))
            .collect();
        let track = choose(&tracks).map_err(Failure::Unsupported)?;
        if tracks.iter().any(|(media, _)| *media == "audio") {
            info!(camera = %self.camera.name, "audio is not recorded");
        }
        let transport = match stream.transport {
            config::Transport::Tcp => Transport::Tcp(TcpTransportOptions::default()),
            config::Transport::Udp => Transport::Udp(UdpTransportOptions::default()),
        };
        let options = SetupOptions::default()
            .transport(transport)
            .frame_format(FrameFormat::MP4);
        session.setup(track, options).await.map_err(explain)?;
        // There is only one track, nothing to synchronise it with.
        let options = PlayOptions::default().initial_timestamp(InitialTimestampPolicy::Permissive);
        let playing = session.play(options).await.map_err(explain)?;
        Ok((playing.demuxed().map_err(explain)?, track))
    }

    async fn receive(&self, sessions: &Arc<SessionGroup>) -> Failure {
        let (mut session, track) = match timeout(CONNECT_TIMEOUT, self.connect(sessions)).await {
            Ok(Ok(connected)) => connected,
            Ok(Err(failure)) => return failure,
            Err(_) => return Failure::Temporary("the camera does not answer".into()),
        };
        let mut first = true;
        // Other items, such as sender reports, must not keep a dead video alive.
        let mut deadline = tokio::time::Instant::now() + FRAME_TIMEOUT;
        loop {
            let frame = match tokio::time::timeout_at(deadline, session.next()).await {
                Ok(Some(Ok(CodecItem::VideoFrame(frame)))) => frame,
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(e))) => return explain(&self.camera.main, &e),
                Ok(None) => return Failure::Temporary("the camera ended the stream".into()),
                Err(_) => return Failure::Temporary("the camera stopped sending video".into()),
            };
            let info = if first || frame.has_new_parameters() {
                match session.streams().get(track).and_then(|s| s.parameters()) {
                    Some(ParametersRef::Video(p)) => match p.mp4_sample_entry().build() {
                        Ok(entry) => {
                            let (width, height) = p.pixel_dimensions();
                            Some(Arc::new(StreamInfo {
                                entry,
                                codec: p.rfc6381_codec().to_owned(),
                                width: u16::try_from(width).unwrap_or(u16::MAX),
                                height: u16::try_from(height).unwrap_or(u16::MAX),
                            }))
                        }
                        Err(e) => return explain(&self.camera.main, &e),
                    },
                    _ => None,
                }
            } else {
                None
            };
            if first && info.is_none() {
                // Without parameters nothing can be decoded or written yet.
                deadline = tokio::time::Instant::now() + FRAME_TIMEOUT;
                self.state
                    .update(|s| s.error = Some("waiting for video parameters".into()));
                continue;
            }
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
            first = false;
            if self.enqueue(frame, info).await.is_err() {
                return Failure::Stopped;
            }
            // Counted from here: waiting for the disk is not the camera's fault.
            deadline = tokio::time::Instant::now() + FRAME_TIMEOUT;
        }
    }

    /// Waits while the queue is full. The camera is then no longer read, which
    /// is better than dropping frames that it would send again or buffer.
    async fn enqueue(&self, frame: VideoFrame, info: Option<Arc<StreamInfo>>) -> Result<(), ()> {
        let arrival = Arrival {
            pts: frame.timestamp().timestamp(),
            wall_ms: now_ms(),
            mono_ms: mono_ms(),
        };
        let lost_packets = frame.loss();
        let key = frame.is_random_access_point();
        let data = frame.into_data();
        let kilobytes = u32::try_from((data.len() / 1024 + 1).min(QUEUE_KB)).unwrap_or(1);
        let queued = 1024 * (QUEUE_KB - self.space.available_permits()) as u64;
        let space = self.space.clone().acquire_many_owned(kilobytes).await;
        self.state.update(|s| {
            s.frames += 1;
            s.lost_packets += u64::from(lost_packets);
            s.last_frame_ms = Some(arrival.wall_ms);
            s.queued_bytes = queued;
        });
        let frame = Frame {
            arrival,
            key,
            lost_packets,
            data,
            info,
            space: Some(space.map_err(drop)?),
        };
        self.queue.send(Message::Frame(frame)).await.map_err(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_grow_and_stay_short_enough() {
        let mut p = Pause(Pause::SHORTEST);
        let seconds: Vec<_> = (0..6).map(|_| p.next().as_secs()).collect();
        assert_eq!(seconds, [1, 2, 4, 8, 10, 10]);
        p.reset();
        assert_eq!(p.next().as_secs(), 1);
        // Worst case after a camera returns: a whole pause, then a slow connect.
        assert!(LONGEST_PAUSE + CONNECT_TIMEOUT < Duration::from_secs(30));
    }

    #[test]
    fn unsupported_video_is_explained() {
        assert_eq!(choose(&[("audio", "pcma"), ("video", "h265")]), Ok(1));
        let error = choose(&[("video", "av1")]).unwrap_err();
        assert!(
            error.contains("AV1") && error.contains("H.264 or H.265"),
            "{error}"
        );
        assert!(
            choose(&[("audio", "pcma")])
                .unwrap_err()
                .contains("no video")
        );
    }
}
