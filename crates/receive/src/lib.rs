//! Receives one stream of a camera and connects again when it fails.
//!
//! What happens to the frames is up to the [`Sink`]: `record` writes the main
//! streams to disk, `analyze` looks at the substreams.

mod timeline;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use config::Stream;
use futures::StreamExt;
use retina::client::{
    Credentials, Demuxed, Described, InitialTimestampPolicy, PlayOptions, Session, SessionGroup,
    SessionOptions, SetupOptions, TcpTransportOptions, Transport, UdpTransportOptions,
};
use retina::codec::{CodecItem, ParametersRef};
use tokio::time::{sleep, timeout};
use tracing::{info, warn};

pub use retina::codec::{FrameFormat, VideoFrame, VideoParameters};
pub use timeline::{Arrival, JUMP_MS, Timeline, to_ms};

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

pub fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// Time since the first call. Unlike the wall clock it is never set.
pub fn mono_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let since = START.get_or_init(Instant::now).elapsed();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

impl Arrival {
    /// A frame that has just been received.
    pub fn now(frame: &VideoFrame) -> Self {
        Self {
            pts: frame.timestamp().timestamp(),
            wall_ms: now_ms(),
            mono_ms: mono_ms(),
        }
    }
}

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
pub enum Failure {
    /// Worth trying again soon.
    Temporary(String),
    Unsupported(String),
    /// Nobody wants the frames any more; the process is shutting down.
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

/// The video track to receive, or why there is none.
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
            "the camera sends {}, which is not supported; set this stream to H.264 or H.265",
            encoding.to_ascii_uppercase()
        ),
        None => "the camera offers no video in this stream".into(),
    })
}

/// Takes what a camera sends.
pub trait Sink: Send {
    /// A new attempt to connect begins.
    fn connecting(&mut self);
    /// The camera sends video, but not yet what is needed to decode it.
    fn incomplete(&mut self) {}
    /// `parameters` come with the first frame and whenever they change. Frames
    /// are not read from the camera while this waits.
    fn frame(
        &mut self,
        frame: VideoFrame,
        parameters: Option<&VideoParameters>,
    ) -> impl Future<Output = Result<(), Failure>> + Send;
    /// The connection ended. The next attempt follows after a pause.
    fn ended(&mut self, reason: Option<&str>) -> impl Future<Output = Result<(), Failure>> + Send;
}

/// One stream of one camera.
pub struct Receiver<'a> {
    pub name: &'a str,
    pub stream: &'a Stream,
    pub format: FrameFormat,
}

impl Receiver<'_> {
    /// Runs until the sink stops it or the task is cancelled.
    pub async fn run(&self, sink: &mut impl Sink) {
        let mut pause = Pause(Pause::SHORTEST);
        let mut last_failure = String::new();
        let mut failures = 0u32;
        let sessions = Arc::new(SessionGroup::default().named(self.name.to_owned()));
        loop {
            sink.connecting();
            let started = tokio::time::Instant::now();
            // Some servers keep sending over UDP until an old session expires.
            let old = sessions.stale_sessions();
            if old.num_sessions > 0 {
                let _ = timeout(Duration::from_secs(5), sessions.await_stale_sessions(&old)).await;
            }
            let (text, wait) = match self.receive(&sessions, sink).await {
                Failure::Stopped => {
                    let _ = sink.ended(None).await;
                    return;
                }
                Failure::Unsupported(text) => (text, PAUSE_IF_UNSUPPORTED),
                Failure::Temporary(text) => {
                    if started.elapsed() >= GOOD_CONNECTION {
                        pause.reset();
                    }
                    (text, pause.next())
                }
            };
            if sink.ended(Some(&text)).await.is_err() {
                return;
            }
            // A camera may be off for weeks; the log should survive that.
            failures = if last_failure == text {
                failures + 1
            } else {
                1
            };
            if failures == 1 || failures.is_multiple_of(LOG_EVERY) {
                warn!(camera = %self.name, "{text}; attempt {failures}, next in {} s", wait.as_secs());
            }
            last_failure = text;
            sleep(wait).await;
        }
    }

    async fn connect(&self, sessions: &Arc<SessionGroup>) -> Result<(Demuxed, usize), Failure> {
        let stream = self.stream;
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
            info!(camera = %self.name, "audio is not used");
        }
        let transport = match stream.transport {
            config::Transport::Tcp => Transport::Tcp(TcpTransportOptions::default()),
            config::Transport::Udp => Transport::Udp(UdpTransportOptions::default()),
        };
        let options = SetupOptions::default()
            .transport(transport)
            .frame_format(self.format);
        session.setup(track, options).await.map_err(explain)?;
        // There is only one track, nothing to synchronise it with.
        let options = PlayOptions::default().initial_timestamp(InitialTimestampPolicy::Permissive);
        let playing = session.play(options).await.map_err(explain)?;
        Ok((playing.demuxed().map_err(explain)?, track))
    }

    async fn receive(&self, sessions: &Arc<SessionGroup>, sink: &mut impl Sink) -> Failure {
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
                Ok(Some(Err(e))) => return explain(self.stream, &e),
                Ok(None) => return Failure::Temporary("the camera ended the stream".into()),
                Err(_) => return Failure::Temporary("the camera stopped sending video".into()),
            };
            let parameters = if first || frame.has_new_parameters() {
                match session.streams().get(track).and_then(|s| s.parameters()) {
                    Some(ParametersRef::Video(p)) => Some(p),
                    _ => None,
                }
            } else {
                None
            };
            if first && parameters.is_none() {
                // Without parameters nothing can be decoded or written yet.
                sink.incomplete();
            } else {
                first = false;
                if let Err(failure) = sink.frame(frame, parameters).await {
                    return failure;
                }
            }
            // Counted from here: waiting for the sink is not the camera's fault.
            deadline = tokio::time::Instant::now() + FRAME_TIMEOUT;
        }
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
