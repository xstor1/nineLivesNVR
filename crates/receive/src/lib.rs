//! Receives one stream of a camera and connects again when it fails.
//!
//! What happens to the frames is up to the [`Sink`]: `record` writes the main
//! streams to disk, `analyze` looks at the substreams.

mod glance;
mod sound;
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
use sound::{Hearing, Together};
use tokio::time::{sleep, timeout};
use tracing::{debug, warn};

pub use glance::{Glance, glance};
pub use retina::codec::{AudioFrame, AudioParameters, FrameFormat, VideoFrame, VideoParameters};
pub use timeline::{Arrival, JUMP_MS, Timeline, to_ms};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest time without a frame before the connection counts as dead.
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest time without a frame once a packet made no sense. One such packet
/// costs a picture, and connecting again would cost a second of video.
const BROKEN_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest time without a whole picture while packets get lost. What follows a
/// lost keyframe is decoded with faults that add up, nobody can jump into it,
/// and a file that begins there cannot be played at all. Cameras send a
/// keyframe to a new connection, so it is worth the second that it costs.
const KEYFRAME_TIMEOUT: Duration = Duration::from_secs(60);
/// Why such a connection ended.
pub const DAMAGED: &str = "packets from the camera get lost, no whole picture came for a minute";
/// A camera has to be recorded again within 30 s after it comes back, so the
/// pause plus the time to connect must stay well below that.
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
/// A camera that starts again is back within minutes, and until it is connected
/// to nothing of it is recorded.
const PAUSE_IF_AWAY: Duration = Duration::from_secs(1);
/// After so many attempts, at least ten minutes, it is not only starting again.
const SOON: u32 = 600;
/// Trying often does not help when the camera has to be set up differently.
const PAUSE_IF_UNSUPPORTED: Duration = Duration::from_secs(60);
/// Repeated failures are logged once per this many attempts, about hourly.
const LOG_EVERY: u32 = 360;
/// How many old sessions were still there after waiting for them. Some servers keep
/// sending over UDP until an old session expires. A camera that is away does not
/// answer, so waiting for the same again is no use.
#[derive(Default)]
struct OldSessions(usize);

impl OldSessions {
    fn are_waited_for(&mut self, now: usize) -> bool {
        let more = now > self.0;
        self.0 = self.0.min(now);
        more
    }
}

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

/// Attempts to connect that failed since the last good connection.
#[derive(Debug, Default)]
struct Pause(u32);

impl Pause {
    /// How long to wait after a connection that lasted this long. A good one is
    /// made again at once: if the camera only stumbled, waiting loses video.
    fn after(&mut self, lasted: Duration, refused: bool) -> Duration {
        if lasted >= GOOD_CONNECTION {
            self.0 = 0;
            return Duration::ZERO;
        }
        self.0 = self.0.saturating_add(1);
        // Many cameras lock out whoever tries a wrong password too often.
        let growing = Duration::from_secs(1 << (self.0 - 1).min(4)).min(LONGEST_PAUSE);
        if refused || self.0 > SOON {
            growing
        } else {
            growing.min(PAUSE_IF_AWAY)
        }
    }
}

/// Tells whether the pictures of a connection can still be decoded.
struct Wholeness {
    /// The last keyframe, or the start of the connection.
    since: Instant,
    lost: bool,
}

impl Wholeness {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            lost: false,
        }
    }

    /// Adds a frame and returns whether to connect again. A camera may send
    /// keyframes rarely on purpose, that alone is no reason.
    fn is_hopeless(&mut self, key: bool, lost_packets: u16, now: Instant) -> bool {
        if key {
            *self = Self::new(now);
            return false;
        }
        self.lost |= lost_packets > 0;
        self.lost && now.duration_since(self.since) >= KEYFRAME_TIMEOUT
    }
}

/// Why a connection ended, in words for the owner of the camera.
#[derive(Debug)]
pub enum Failure {
    /// Worth trying again soon.
    Temporary(String),
    /// The login was refused, or go2rtc does not say whether it was.
    Refused(String),
    Unsupported(String),
    /// Nobody wants the frames any more; the process is shutting down.
    Stopped,
}

fn explain(stream: &Stream, error: &retina::Error) -> Failure {
    let text = match error.status_code() {
        Some(401 | 403) => {
            let text = "the camera refused the login, check username and password";
            return Failure::Refused(text.into());
        }
        // go2rtc says no more than that.
        _ if stream.relayed.is_some() => {
            let text =
                "the camera does not answer or refuses, check address, username and password";
            return Failure::Refused(text.into());
        }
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

/// What cannot go on after an error.
#[derive(Debug, PartialEq)]
enum Broken {
    /// A packet with a part of the picture. The next one may be good again.
    Packet,
    /// Only a report about the stream. The pictures are not touched.
    Report,
    Connection,
}

/// The library tells this only in the text, where it names the packet. It can
/// still read what follows, because the length of a packet stands before it.
fn what_is_broken(error: &str) -> Broken {
    let names = |what: &str| error.lines().any(|l| l.starts_with(what));
    if names("seq: ") || error.starts_with("corrupt RTP header") {
        Broken::Packet
    } else if names("pkt: ") {
        Broken::Report
    } else {
        Broken::Connection
    }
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
    /// A packet made no sense and was left out. A picture is missing or damaged.
    fn broken(&mut self) {}
    /// `parameters` come with the first frame and whenever they change. Frames
    /// are not read from the camera while this waits.
    fn frame(
        &mut self,
        frame: VideoFrame,
        parameters: Option<&VideoParameters>,
    ) -> impl Future<Output = Result<(), Failure>> + Send;
    /// Said once for each connection, before the first frame. Without parameters
    /// there will be no sound.
    fn hears(&mut self, _: Option<&AudioParameters>) {}
    /// Comes between the frames in the order in which the camera sends it. If the
    /// camera says so, `picture` is the timestamp of a frame at the same moment.
    fn sound(
        &mut self,
        _: AudioFrame,
        _picture: Option<i64>,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(Ok(()))
    }
    /// The connection ended. The next attempt follows after a pause.
    fn ended(&mut self, reason: Option<&str>) -> impl Future<Output = Result<(), Failure>> + Send;
}

/// One stream of one camera.
pub struct Receiver<'a> {
    pub name: &'a str,
    pub stream: &'a Stream,
    pub format: FrameFormat,
    /// Sound is wanted, if the camera has any that can be used.
    pub sound: bool,
}

/// What a connection carries.
struct Connected {
    session: Demuxed,
    video: usize,
    sound: Option<usize>,
}

impl Receiver<'_> {
    /// Runs until the sink stops it or the task is cancelled.
    pub async fn run(&self, sink: &mut impl Sink) {
        let mut pause = Pause::default();
        let mut last_failure = String::new();
        let mut failures = 0u32;
        let sessions = Arc::new(SessionGroup::default().named(self.name.to_owned()));
        let mut hearing = Hearing::default();
        let mut old_ones = OldSessions::default();
        loop {
            sink.connecting();
            let started = tokio::time::Instant::now();
            let old = sessions.stale_sessions();
            if old_ones.are_waited_for(old.num_sessions) {
                let _ = timeout(Duration::from_secs(5), sessions.await_stale_sessions(&old)).await;
                old_ones.0 = sessions.stale_sessions().num_sessions;
            }
            let (text, wait) = match self.receive(&sessions, sink, &mut hearing).await {
                Failure::Stopped => {
                    let _ = sink.ended(None).await;
                    return;
                }
                Failure::Unsupported(text) => (text, PAUSE_IF_UNSUPPORTED),
                Failure::Temporary(text) => (text, pause.after(started.elapsed(), false)),
                Failure::Refused(text) => (text, pause.after(started.elapsed(), true)),
            };
            if started.elapsed() >= GOOD_CONNECTION {
                old_ones = OldSessions::default();
            }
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

    async fn connect(
        &self,
        sessions: &Arc<SessionGroup>,
        hearing: &mut Hearing,
    ) -> Result<Connected, Failure> {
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
        let sound = if self.sound && hearing.is_wanted(Instant::now()) {
            let offered = sound::choose(&tracks);
            hearing.tell(self.name, &offered);
            offered.ok()
        } else {
            None
        };
        let transport = match stream.transport {
            config::Transport::Tcp => Transport::Tcp(TcpTransportOptions::default()),
            config::Transport::Udp => Transport::Udp(UdpTransportOptions::default()),
        };
        let setup = |transport| {
            SetupOptions::default()
                .transport(transport)
                .frame_format(self.format)
        };
        session
            .setup(track, setup(transport.clone()))
            .await
            .map_err(explain)?;
        let mut heard = None;
        if let Some(sound) = sound {
            match session.setup(sound, setup(transport)).await {
                Ok(()) => heard = Some(sound),
                // The next connection does without it.
                Err(e) => {
                    hearing.give_up(self.name, Instant::now());
                    return Err(explain(e));
                }
            }
        }
        // Sound is put to the pictures by when it arrives. What cameras say about
        // the time of both together is often wrong.
        let policy = match heard {
            Some(_) => InitialTimestampPolicy::Ignore,
            None => InitialTimestampPolicy::Permissive,
        };
        let options = PlayOptions::default().initial_timestamp(policy);
        let playing = session.play(options).await.map_err(explain)?;
        Ok(Connected {
            session: playing.demuxed().map_err(explain)?,
            video: track,
            sound: heard,
        })
    }

    async fn receive(
        &self,
        sessions: &Arc<SessionGroup>,
        sink: &mut impl Sink,
        hearing: &mut Hearing,
    ) -> Failure {
        let connected = timeout(CONNECT_TIMEOUT, self.connect(sessions, hearing)).await;
        let Connected {
            mut session,
            video: track,
            sound,
        } = match connected {
            Ok(Ok(connected)) => connected,
            Ok(Err(failure)) => return failure,
            Err(_) => return Failure::Temporary("the camera does not answer".into()),
        };
        let parameters = sound.and_then(|i| session.streams().get(i)?.parameters());
        let mut hears = false;
        let mut together = Together::default();
        sink.hears(match &parameters {
            Some(ParametersRef::Audio(p)) => {
                hears = true;
                Some(p)
            }
            _ => None,
        });
        let mut first = true;
        let mut whole = Wholeness::new(Instant::now());
        // Since the last frame, and what was wrong with the last of them.
        let mut broken = 0u16;
        let mut complaint = None;
        let mut left_out = 0u32;
        let mut heard = false;
        // Other items, such as sender reports, must not keep a dead video alive.
        let mut deadline = tokio::time::Instant::now() + FRAME_TIMEOUT;
        loop {
            let frame = match tokio::time::timeout_at(deadline, session.next()).await {
                Ok(Some(Ok(CodecItem::VideoFrame(frame)))) => frame,
                Ok(Some(Ok(CodecItem::AudioFrame(frame)))) => {
                    heard = true;
                    // Before the first picture there is nothing it belongs to.
                    let pts = frame.timestamp().timestamp();
                    if hears
                        && !first
                        && let Err(failure) = sink.sound(frame, together.picture(pts)).await
                    {
                        return failure;
                    }
                    continue;
                }
                Ok(Some(Ok(CodecItem::Rtcp(packet)))) => {
                    if packet.stream_id() == track || sound == Some(packet.stream_id()) {
                        together.note(&packet, packet.stream_id() != track);
                    }
                    continue;
                }
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(e))) if what_is_broken(&e.to_string()) == Broken::Report => {
                    if tokio::time::Instant::now() >= deadline {
                        return explain(self.stream, &e);
                    }
                    let text = e.to_string();
                    let text = self.stream.redact(text.lines().next().unwrap_or_default());
                    debug!(camera = %self.name, "left out a report that cannot be read: {text}");
                    continue;
                }
                // Sound that never came may be of a kind that cannot be understood.
                Ok(Some(Err(e)))
                    if what_is_broken(&e.to_string()) == Broken::Packet
                        && (sound.is_none() || heard) =>
                {
                    let now = tokio::time::Instant::now();
                    if broken == 0 {
                        deadline = deadline.min(now + BROKEN_TIMEOUT);
                    }
                    let failure = explain(self.stream, &e);
                    if now >= deadline {
                        return failure;
                    }
                    if left_out.is_multiple_of(LOG_EVERY)
                        && let Failure::Temporary(text) = &failure
                    {
                        warn!(camera = %self.name, "left out a broken packet: {text}");
                    }
                    left_out = left_out.saturating_add(1);
                    broken = broken.saturating_add(1);
                    complaint = Some(failure);
                    sink.broken();
                    continue;
                }
                Ok(Some(Err(e))) => {
                    if sound.is_some() {
                        hearing.failed(self.name, Instant::now());
                    }
                    return explain(self.stream, &e);
                }
                Ok(None) => {
                    let ended = || Failure::Temporary("the camera ended the stream".into());
                    return complaint.unwrap_or_else(ended);
                }
                Err(_) => {
                    let silent = || Failure::Temporary("the camera stopped sending video".into());
                    return complaint.unwrap_or_else(silent);
                }
            };
            let lost = frame.loss().saturating_add(std::mem::take(&mut broken));
            complaint = None;
            if whole.is_hopeless(frame.is_random_access_point(), lost, Instant::now()) {
                return Failure::Temporary(DAMAGED.into());
            }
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
        let seconds = |p: &mut Pause, n: u32, refused| -> Vec<_> {
            let short = Duration::from_millis(10);
            (0..n).map(|_| p.after(short, refused).as_secs()).collect()
        };
        let mut p = Pause::default();
        assert_eq!(seconds(&mut p, 6, true), [1, 2, 4, 8, 10, 10]);
        // A connection that was good may only have stumbled, and every second of
        // waiting is a second without a recording.
        assert_eq!(p.after(GOOD_CONNECTION, false), Duration::ZERO);
        // It did not help. The camera may be starting again.
        assert_eq!(seconds(&mut p, 5, false), [1, 1, 1, 1, 1]);
        assert_eq!(seconds(&mut p, 600, false).last(), Some(&10));
        // Worst case after a camera returns: a whole pause, then a slow connect.
        assert!(LONGEST_PAUSE + CONNECT_TIMEOUT < Duration::from_secs(30));
    }

    #[test]
    fn an_old_session_is_waited_for_once() {
        let mut old = OldSessions::default();
        assert!(!old.are_waited_for(0));
        assert!(old.are_waited_for(1));
        old.0 = 1;
        assert!(!old.are_waited_for(1), "it was in vain");
        assert!(old.are_waited_for(2));
        // It expired meanwhile, so the next one is another.
        old.0 = 1;
        assert!(!old.are_waited_for(0));
        assert!(old.are_waited_for(1));
    }

    #[test]
    fn a_connection_that_loses_its_keyframes_is_given_up() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        // Seen on a real camera: each keyframe gets lost, the rest arrives.
        let mut w = Wholeness::new(start);
        assert!(!w.is_hopeless(true, 0, at(0)));
        let given_up =
            (1..200).find(|s| w.is_hopeless(false, if s % 5 == 0 { 1250 } else { 0 }, at(*s)));
        assert_eq!(given_up, Some(60));

        // Rare keyframes without a loss are how the camera is set up.
        let mut w = Wholeness::new(start);
        assert!((1..600).all(|s| !w.is_hopeless(false, 0, at(s))));

        // A loss is repaired by the next keyframe.
        let mut w = Wholeness::new(start);
        assert!((1..600).all(|s| !w.is_hopeless(s % 50 == 0, u16::from(s == 3), at(s))));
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
