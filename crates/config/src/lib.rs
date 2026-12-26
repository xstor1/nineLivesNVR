//! Configuration file shared by all processes.
//!
//! Loading reports every problem at once, in words a camera owner understands,
//! and never repeats passwords.

mod cameras;
mod copies;
mod detect;
mod general;
mod keep;
mod notify;
mod own_events;
mod watch;

use std::collections::BTreeSet;
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use url::Url;

pub use cameras::{Settings, View, write_private};
pub use copies::Copies;
pub use detect::{CameraDetect, Detect, Ignored, Object, Polygon, Zone};
pub use general::General;
pub use keep::{Keep, KeepRules, Keeping};
pub use notify::{Alive, Format, Mqtt, Notify, When};
pub use own_events::{OWN_EVENT_SOURCE, OwnEvent, OwnEvents};
pub use watch::Watch;

use general::{Files, laid_over};

/// The only place that defines the name of the product.
pub const APP_NAME: &str = "nvr";
/// Name that people see on the pages.
pub const TITLE: &str = "Ninelives";

/// A value that must not show up in logs, errors or API responses.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[hidden]")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Tcp,
    Udp,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub storage: Storage,
    pub api: Api,
    pub detect: Detect,
    pub search: Search,
    pub describe: Option<Describe>,
    pub recognise: Recognise,
    pub notify: Vec<Notify>,
    pub alive: Option<Alive>,
    pub mqtt: Option<Mqtt>,
    pub copies: Option<Copies>,
    pub cameras: Arc<[Camera]>,
    pub others: Vec<Other>,
}

/// A camera that is switched off or was removed, but may still have recordings.
#[derive(Debug, Clone)]
pub struct Other {
    pub name: String,
    pub keep: KeepRules,
    pub detects: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    /// Directory for video. Must exist, so that an unmounted disk is noticed.
    pub recordings: PathBuf,
    /// Directory for databases, preferably on an SSD.
    pub data: PathBuf,
    /// Directory for parts of recordings that are kept until somebody deletes
    /// them. Without it nothing can be exported on the server.
    pub exports: Option<PathBuf>,
    #[serde(default = "default_min_free_gb")]
    pub min_free_gb: f64,
    pub max_gb: Option<f64>,
    /// Keeps a copy of settings, names and events beside the recordings, for when the
    /// disk with the data breaks.
    #[serde(default = "default_true")]
    pub backup: bool,
    /// All recordings. Missing means as long as there is space.
    keep_days: Option<Keep>,
    /// Recordings with motion, and those with events, can stay longer.
    keep_motion_days: Option<Keep>,
    keep_events_days: Option<Keep>,
    /// What still belongs to an event.
    #[serde(default = "default_margin_s")]
    pub before_event_s: f64,
    #[serde(default = "default_margin_s")]
    pub after_event_s: f64,
}

/// `[search]`: finding events by a description.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Search {
    pub enabled: bool,
    /// Directory with the files made by `models/export_search.py`.
    pub model: PathBuf,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            enabled: true,
            model: "/usr/share/nvr/models/search".into(),
        }
    }
}

/// `[recognise]`: number plates and faces. Both are only looked for when somebody
/// switches them on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Recognise {
    pub plates: bool,
    pub faces: bool,
    /// Directory with the files made by `models/export_details.py`.
    pub model: PathBuf,
}

impl Default for Recognise {
    fn default() -> Self {
        Self {
            plates: false,
            faces: false,
            model: "/usr/share/nvr/models/details".into(),
        }
    }
}

/// `[describe]`: descriptions of events by a language model.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Describe {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Address of a server that speaks the protocol of OpenAI, without a path.
    pub server: String,
    /// For servers with several models.
    pub model: Option<String>,
}

impl Describe {
    fn check(&mut self, problems: &mut Vec<String>) {
        let url = Url::parse(&self.server).ok().filter(|u| {
            // There is no encryption, so nothing else than an address in the
            // local network makes sense.
            u.scheme() == "http"
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
                && matches!(u.path(), "/" | "/v1" | "/v1/")
                && u.query().is_none()
        });
        match url {
            Some(url) => self.server = url[..url::Position::BeforePath].to_owned(),
            None => problems.push(
                "describe: server must be an address such as \"http://127.0.0.1:8081\"".into(),
            ),
        }
    }
}

fn default_margin_s() -> f64 {
    5.0
}

/// Among the data: the mark of the disk that was used last.
pub const KNOWN_DISK: &str = "recordings-disk";
/// The same on the disk itself.
pub const DISK_MARK: &str = ".recordings-disk";

fn default_min_free_gb() -> f64 {
    20.0
}

impl Storage {
    pub fn recorder_db(&self) -> PathBuf {
        self.data.join("recorder.db")
    }
    /// Where the analysis answers questions of the web server.
    pub fn questions_socket(&self) -> PathBuf {
        self.data.join("questions.sock")
    }
    /// Where the analysis hands out pictures of the cameras.
    pub fn pictures_socket(&self) -> PathBuf {
        self.data.join("pictures.sock")
    }
    /// What each camera usually shows, so that somebody notices if one is covered.
    pub fn views(&self) -> PathBuf {
        self.data.join("views")
    }
    /// How busy the computer was, written by the web server.
    pub fn system_history(&self) -> PathBuf {
        self.data.join("system.json")
    }
    /// Up to when each person has looked through the events.
    pub fn seen_file(&self) -> PathBuf {
        self.data.join("seen.json")
    }
    /// Who is logged in, without anything that would let somebody in.
    pub fn sessions_file(&self) -> PathBuf {
        self.data.join("sessions.json")
    }
    /// Moments that people or other programs have marked. Only the web server writes to it.
    pub fn bookmarks_db(&self) -> PathBuf {
        self.data.join("bookmarks.db")
    }
    /// Who has done what. Only the web server writes to it.
    pub fn log_db(&self) -> PathBuf {
        self.data.join("log.db")
    }
    /// What has been copied to another place.
    pub fn copies_db(&self) -> PathBuf {
        self.data.join("copies.db")
    }
    /// With which somebody without a login may watch an export.
    pub fn links_file(&self) -> PathBuf {
        self.data.join("links.json")
    }
    /// With which other programs may ask.
    pub fn keys_file(&self) -> PathBuf {
        self.data.join("keys.json")
    }
    /// Whether people are at home, and until when messages rest.
    pub fn mode_file(&self) -> PathBuf {
        self.data.join("mode.json")
    }
    /// How it switches by itself, and whose phones belong here.
    pub fn home_file(&self) -> PathBuf {
        self.data.join("home.json")
    }
    /// Which summary of the day was sent last.
    pub fn daily_file(&self) -> PathBuf {
        self.data.join("daily.json")
    }
    /// Tells which disk the recordings are on, among the data and on that disk. The
    /// recorder writes both if it is a disk of its own.
    pub fn disk_marks(&self) -> [PathBuf; 2] {
        [self.data.join(KNOWN_DISK), self.recordings.join(DISK_MARK)]
    }
    /// Names of people and number plates.
    pub fn known_db(&self) -> PathBuf {
        self.data.join("known.db")
    }
    pub fn events_db(&self) -> PathBuf {
        self.data.join("events.db")
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Api {
    pub listen: SocketAddr,
    /// Set when browsers reach the server over HTTPS; login cookies then
    /// never travel unencrypted.
    pub https: bool,
    /// Address of go2rtc, which has to run on the same machine or network.
    pub go2rtc: Url,
    /// How long it is known who has done what. With 0 nothing is noted.
    pub log_days: u32,
    pub user: Vec<User>,
}

impl Default for Api {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            https: false,
            go2rtc: GO2RTC.clone(),
            log_days: 90,
            user: Vec::new(),
        }
    }
}

static GO2RTC: std::sync::LazyLock<Url> = std::sync::LazyLock::new(|| {
    #[allow(clippy::expect_used, reason = "constant, covered by a test")]
    Url::parse("http://127.0.0.1:1984").expect("constant address")
});

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub name: String,
    pub password_hash: Secret,
    #[serde(default)]
    pub role: Role,
    /// The only cameras a viewer can see, by name. `None` stands for all, also those
    /// that are added later. One that does not exist is no mistake: it may have been
    /// removed.
    #[serde(default)]
    pub cameras: Option<Vec<String>>,
    /// Shared with an app on the phone of this person, whose codes are then needed to
    /// log in. In base 32, as such apps want it.
    #[serde(default)]
    pub code_key: Option<Secret>,
    /// Devices that log this person in without the password.
    #[serde(default)]
    pub passkeys: Vec<Passkey>,
}

/// What is known about a device that can log somebody in. None of it is secret.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Passkey {
    /// Made by the device, in base64 for addresses, as the key.
    pub id: String,
    pub name: String,
    /// The name of the server for which it was made. It works for no other.
    pub host: String,
    /// The number of the kind of signature, as in WebAuthn.
    pub algorithm: i64,
    /// The public one.
    pub key: String,
    pub made_ms: i64,
}

/// Whole groups of base 32, and long enough that nobody can guess it.
pub fn valid_code_key(key: &str) -> bool {
    (32..=128).contains(&key.len())
        && key.len().is_multiple_of(8)
        && key.bytes().all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7'))
}

/// What somebody may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    Admin,
    /// May watch, but change nothing.
    Viewer,
}

/// A camera stream; the address never contains credentials.
#[derive(Clone, PartialEq)]
pub struct Stream {
    /// Always RTSP. Of a relayed stream it is the one that go2rtc offers.
    pub url: Url,
    pub credentials: Option<(String, Secret)>,
    pub transport: Transport,
    /// Where go2rtc gets a stream that the recorder does not understand.
    pub relayed: Option<Origin>,
}

/// The real place of a relayed stream.
#[derive(Clone, PartialEq)]
pub struct Origin {
    pub url: Url,
    pub credentials: Option<(String, Secret)>,
}

/// Where a camera takes orders and questions, and who asks.
#[derive(Clone, PartialEq)]
pub struct Turning {
    pub host: String,
    pub port: u16,
    pub credentials: Option<(String, Secret)>,
}

impl fmt::Debug for Turning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ONVIF at {}:{}", self.host, self.port)
    }
}

/// Streams that go2rtc turns into RTSP without touching the video.
const RELAYED: [&str; 8] = [
    "rtsps", "rtspx", "rtmp", "rtmps", "http", "https", "dvrip", "bubble",
];

/// Whether a camera with an address of this kind can be recorded.
pub fn receives(scheme: &str) -> bool {
    scheme == "rtsp" || RELAYED.contains(&scheme)
}

impl Api {
    /// Where go2rtc offers RTSP. The port follows from the other one, so that
    /// two installations on one computer stay apart.
    pub fn relay(&self, name: &str) -> Url {
        let port = self.go2rtc.port().unwrap_or(80);
        let mut url = self.go2rtc.clone();
        let port = port.checked_add(10_000).unwrap_or_else(|| port - 10_000);
        let address = format!(
            "rtsp://{}:{port}/{name}",
            url.host_str().unwrap_or("127.0.0.1")
        );
        if let Ok(relay) = Url::parse(&address) {
            url = relay;
        }
        url
    }
}

impl fmt::Debug for Stream {
    /// Query strings may carry passwords too, so only the host is shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "stream at {}", self.origin().0.host_str().unwrap_or("?"))
    }
}

impl Stream {
    /// Where the video comes from in the end, and the login for it.
    pub fn origin(&self) -> (&Url, Option<&(String, Secret)>) {
        match &self.relayed {
            Some(o) => (&o.url, o.credentials.as_ref()),
            None => (&self.url, self.credentials.as_ref()),
        }
    }

    /// Lets go2rtc fetch the stream if the recorder cannot.
    fn relay(mut self, api: &Api, name: &str) -> Self {
        if self.url.scheme() != "rtsp" {
            let url = std::mem::replace(&mut self.url, api.relay(name));
            self.relayed = Some(Origin {
                url,
                credentials: self.credentials.take(),
            });
            self.transport = Transport::Tcp;
        }
        self
    }

    /// Removes everything secret from a message made by a library.
    pub fn redact(&self, message: &str) -> String {
        let (url, credentials) = self.origin();
        let mut secrets = vec![url.query().unwrap_or_default().to_owned()];
        if let Some((_, password)) = credentials {
            let encoded = url::form_urlencoded::byte_serialize(password.reveal().as_bytes());
            secrets.push(encoded.collect());
            secrets.push(password.reveal().to_owned());
        }
        secrets.retain(|s| !s.is_empty());
        secrets
            .iter()
            .fold(message.to_owned(), |m, s| m.replace(s, "[hidden]"))
    }

    /// Address including credentials, for the configuration of go2rtc only.
    pub fn url_with_credentials(&self) -> Secret {
        let (url, credentials) = self.origin();
        let mut url = url.clone();
        if let Some((user, password)) = credentials {
            // Both calls only fail for addresses without a host, which `load` refuses.
            let _ = url.set_username(user);
            let _ = url.set_password(Some(password.reveal()));
        }
        Secret::new(url)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    /// Used in file names and addresses, so it cannot change freely.
    pub name: String,
    pub title: String,
    /// Cameras with the same one can be shown together.
    pub groups: Vec<String>,
    pub main: Stream,
    pub sub: Option<Stream>,
    pub keep: KeepRules,
    /// Always `None` without a substream: only that one is analysed.
    pub detect: Option<CameraDetect>,
    /// `None` if it stands still.
    pub turning: Option<Turning>,
    /// `None` if nobody wants to know what it notices itself.
    pub own_events: Option<OwnEvents>,
    /// Sound is recorded, too, and can be heard live.
    pub sound: bool,
}

impl Camera {
    /// Name of the full picture in go2rtc. Names of cameras have no dot.
    pub fn full(name: &str) -> String {
        format!("{name}.main")
    }
    /// Whether somebody wants to know that it is covered or turned. One that can turn
    /// shows something else all the time.
    pub fn watches_view(&self) -> bool {
        self.turning.is_none() && self.detect.as_ref().is_some_and(|d| d.watch_view)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    storage: Storage,
    #[serde(default)]
    api: Api,
    #[serde(default)]
    detect: Detect,
    #[serde(default)]
    search: Search,
    describe: Option<Describe>,
    #[serde(default)]
    recognise: Recognise,
    #[serde(default)]
    notify: Vec<Notify>,
    alive: Option<Alive>,
    mqtt: Option<Mqtt>,
    copies: Option<Copies>,
    #[serde(default)]
    camera: Vec<RawCamera>,
}

/// `cameras.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCameras {
    #[serde(default)]
    camera: Vec<RawCamera>,
    #[serde(default)]
    removed: Vec<RawRemoved>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRemoved {
    name: String,
    keep_days: Option<Keep>,
    keep_motion_days: Option<Keep>,
    keep_events_days: Option<Keep>,
}

#[derive(Deserialize)]
#[serde(untagged, expecting = "a name or a list of names")]
enum Groups {
    One(String),
    Many(Vec<String>),
}

impl Groups {
    fn names(self) -> Vec<String> {
        let mut names = match self {
            Self::One(name) => vec![name],
            Self::Many(names) => names,
        };
        names.retain(|n| !n.trim().is_empty());
        names
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCamera {
    name: String,
    title: Option<String>,
    group: Option<Groups>,
    main: Secret,
    sub: Option<Secret>,
    username: Option<String>,
    password: Option<Secret>,
    password_env: Option<String>,
    #[serde(default)]
    transport: Transport,
    keep_days: Option<Keep>,
    keep_motion_days: Option<Keep>,
    keep_events_days: Option<Keep>,
    #[serde(default)]
    detect: detect::RawCameraDetect,
    /// Port of ONVIF, if the camera can be turned.
    ptz_port: Option<u16>,
    /// What the camera notices itself and is asked for.
    #[serde(default)]
    own_events: BTreeSet<OwnEvent>,
    /// Many cameras keep users of their own for ONVIF. Otherwise it is that of the streams.
    onvif_username: Option<String>,
    onvif_password: Option<Secret>,
    /// Port of ONVIF for that. Otherwise the one for turning, or 80.
    own_events_port: Option<u16>,
    /// Off unless wanted: in many places people may be filmed, but not listened to.
    #[serde(default)]
    sound: bool,
    #[serde(default = "default_true")]
    enabled: bool,
}

fn default_true() -> bool {
    true
}

/// Everything that is wrong with a configuration file.
#[derive(Debug)]
pub struct Problems(pub Vec<String>);

impl fmt::Display for Problems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the configuration is not usable:")?;
        for p in &self.0 {
            write!(f, "\n  - {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Problems {}

/// Names become directories and parts of addresses.
pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Config {
    /// How long events have to be known: also as long as recordings are kept
    /// because of them.
    pub fn event_days(&self) -> f64 {
        let own = self.cameras.iter().map(|c| self.storage.keeping(Some(c)));
        let others = self.others.iter().map(|o| self.storage.keeping_by(o.keep));
        own.chain(others)
            .chain([self.storage.keeping(None)])
            .flat_map(|k| [k.motion, k.events])
            .flatten()
            .fold(self.detect.keep_days, f64::max)
    }

    pub fn load(path: &Path) -> Result<Self, Problems> {
        Files::read(path)?.parse()
    }

    pub fn parse(text: &str, env: impl Fn(&str) -> Option<String>) -> Result<Self, Problems> {
        Self::parse_with(text, None, None, env)
    }

    /// `cameras` and `settings` are what people have changed on the web. Each
    /// replaces a part of `text`.
    pub fn parse_with(
        text: &str,
        cameras: Option<&str>,
        settings: Option<&str>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, Problems> {
        // Also with other settings, because its errors tell the line.
        let mut raw: RawConfig = read_toml(text, "")?;
        if let Some(settings) = settings {
            raw = laid_over(text, settings)?;
        }
        let mut removed = Vec::new();
        if let Some(cameras) = cameras {
            let cameras: RawCameras = read_toml(cameras, "cameras.toml, ")?;
            (raw.camera, removed) = (cameras.camera, cameras.removed);
        }
        let mut problems = Vec::new();
        check_storage(&raw.storage, &mut problems);
        check_api(&raw.api, &mut problems);
        raw.detect.check(&mut problems);
        if let Some(describe) = &mut raw.describe {
            describe.check(&mut problems);
        }
        let mut known = BTreeSet::new();
        for rule in &raw.notify {
            rule.check(&mut problems);
            if !known.insert(&rule.name) {
                problems.push(format!("message {:?}: the name is used twice", rule.name));
            }
        }
        if let Some(alive) = &raw.alive {
            alive.check(&mut problems);
        }
        if let Some(mqtt) = &raw.mqtt {
            mqtt.check(&mut problems);
        }
        if let Some(copies) = &raw.copies {
            copies.check(&mut problems);
        }

        let mut names = BTreeSet::new();
        let mut cameras = Vec::new();
        let mut others: Vec<_> = removed
            .into_iter()
            .map(|c| Other {
                name: c.name,
                keep: KeepRules {
                    all: c.keep_days,
                    motion: c.keep_motion_days,
                    events: c.keep_events_days,
                },
                detects: true,
            })
            .collect();
        for c in raw.camera {
            let who = format!("camera {:?}", c.name);
            if !valid_name(&c.name) {
                problems.push(format!(
                    "{who}: the name may contain letters without accents, digits, '-' and '_' \
                     (at most 64); use `title` for the displayed name"
                ));
            }
            // Some file systems do not distinguish upper and lower case.
            if !names.insert(c.name.to_ascii_lowercase()) {
                problems.push(format!("{who}: the name is used twice"));
            }
            let enabled = c.enabled;
            if let Some(camera) = camera(c, &raw.api, &raw.detect, &who, &env, &mut problems) {
                if !enabled {
                    others.push(Other {
                        name: camera.name,
                        keep: camera.keep,
                        detects: camera.detect.is_some(),
                    });
                    continue;
                }
                let keep = raw.storage.keeping(Some(&camera));
                if camera.keep != KeepRules::default() {
                    keep.check(&who, &mut problems);
                }
                if keep.all == Some(0.0) && camera.detect.is_none() {
                    problems.push(format!(
                        "{who}: nothing would be kept, because nothing is detected on it; \
                         set keep_days to more than 0"
                    ));
                }
                cameras.push(camera);
            }
        }
        // Nobody looks at these any more, so mistakes there must not cost anything.
        for other in &mut others {
            let mut wrong = Vec::new();
            raw.storage.keeping_by(other.keep).check("", &mut wrong);
            if !wrong.is_empty() {
                other.keep = KeepRules {
                    all: Some(Keep::Auto),
                    motion: Some(Keep::Auto),
                    events: Some(Keep::Auto),
                };
            }
        }
        if problems.is_empty() {
            Ok(Self {
                storage: raw.storage,
                api: raw.api,
                detect: raw.detect,
                search: raw.search,
                describe: raw.describe.filter(|d| d.enabled),
                recognise: raw.recognise,
                notify: raw.notify,
                alive: raw.alive.filter(|a| a.enabled),
                mqtt: raw.mqtt.filter(|m| m.enabled),
                copies: raw.copies.filter(|c| c.enabled),
                cameras: cameras.into(),
                others,
            })
        } else {
            Err(Problems(problems))
        }
    }
}

fn read_toml<T: serde::de::DeserializeOwned>(text: &str, file: &str) -> Result<T, Problems> {
    toml::from_str(text).map_err(|e| {
        // The full error quotes the line, which may contain a password.
        let line = e
            .span()
            .and_then(|s| text.get(..s.start))
            .map_or(1, |before| before.matches('\n').count() + 1);
        let message = safe_message(e.message());
        Problems(vec![format!("{file}line {line}: {message}")])
    })
}

/// Messages of the TOML parser may quote a value of the wrong type.
fn safe_message(message: &str) -> String {
    let quotes_value = ["invalid type", "invalid value", "unknown variant"]
        .iter()
        .any(|start| message.starts_with(start));
    match message.split_once("expected ") {
        Some((_, expected)) if quotes_value => format!("wrong kind of value, expected {expected}"),
        _ => message.lines().next().unwrap_or_default().to_owned(),
    }
}

fn check_storage(s: &Storage, problems: &mut Vec<String>) {
    for (name, value) in [("min_free_gb", Some(s.min_free_gb)), ("max_gb", s.max_gb)] {
        if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
            problems.push(format!("storage: {name} must be greater than zero"));
        }
    }
    for (name, value) in [
        ("before_event_s", s.before_event_s),
        ("after_event_s", s.after_event_s),
    ] {
        if !(0.0..=600.0).contains(&value) {
            problems.push(format!("storage: {name} must be between 0 and 600"));
        }
    }
    s.keeping(None).check("storage", problems);
    for (name, path) in [("recordings", &s.recordings), ("data", &s.data)] {
        if !path.is_absolute() {
            problems.push(format!("storage: {name} must be an absolute path"));
        }
    }
    if let Some(exports) = &s.exports {
        if !exports.is_absolute() {
            problems.push("storage: exports must be an absolute path".into());
        }
        // The recorder takes directories there for cameras and deletes files.
        if exports.starts_with(&s.recordings) || s.recordings.starts_with(exports) {
            problems.push("storage: exports must not share a directory with recordings".into());
        }
    }
}

fn check_api(api: &Api, problems: &mut Vec<String>) {
    if api.user.is_empty() && !api.listen.ip().is_loopback() {
        problems.push(format!(
            "api: listening on {} needs a login; add an [[api.user]] section or listen on 127.0.0.1",
            api.listen
        ));
    }
    if !api.user.is_empty() && !api.user.iter().any(|u| u.role == Role::Admin) {
        problems.push("api: somebody has to be an admin, or nobody could change anything".into());
    }
    let mut names = BTreeSet::new();
    for u in &api.user {
        if u.name.is_empty() || !names.insert(&u.name) {
            problems.push(format!(
                "api: user name {:?} is empty or used twice",
                u.name
            ));
        }
        if let Some(cameras) = &u.cameras {
            if u.role == Role::Admin {
                problems.push(format!(
                    "api: user {:?} is an admin and sees all cameras; only a viewer can have a list of cameras",
                    u.name
                ));
            }
            for camera in cameras.iter().filter(|c| !valid_name(c)) {
                problems.push(format!(
                    "api: user {:?}: {camera:?} cannot be the name of a camera",
                    u.name
                ));
            }
        }
        // Neither the name of the key nor a part of it: it opens the login.
        if u.code_key
            .as_ref()
            .is_some_and(|k| !valid_code_key(k.reveal()))
        {
            problems.push(format!(
                "api: code_key of user {:?} is not a key; set it up in the browser, or take the line out",
                u.name
            ));
        }
        if !u.password_hash.reveal().starts_with("$argon2id$") {
            problems.push(format!(
                "api: password_hash of user {:?} is not a hash; create one with `{APP_NAME} hash-password`",
                u.name
            ));
        }
    }
    if api.go2rtc.scheme() != "http" || api.go2rtc.host_str().is_none() {
        problems.push("api: go2rtc must be an address like http://127.0.0.1:1984".into());
    }
}

fn camera(
    c: RawCamera,
    api: &Api,
    detect: &Detect,
    who: &str,
    env: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<Camera> {
    if (c.password.is_some() || c.password_env.is_some()) && c.username.is_none() {
        problems.push(format!("{who}: a password needs a username"));
    }
    let password = match (c.password, c.password_env) {
        (Some(_), Some(_)) => {
            problems.push(format!("{who}: use either password or password_env"));
            None
        }
        (Some(p), None) => Some(p),
        (None, Some(name)) => {
            let value = env(&name).map(Secret::new);
            if value.is_none() {
                problems.push(format!("{who}: environment variable {name} is not set"));
            }
            value
        }
        (None, None) => None,
    };
    let credentials = c
        .username
        .map(|u| (u, password.unwrap_or_else(|| Secret::new(""))));
    if c.onvif_password.is_some() && c.onvif_username.is_none() {
        problems.push(format!("{who}: onvif_password needs onvif_username"));
    }
    let onvif_password = c.onvif_password.unwrap_or_else(|| Secret::new(""));
    let onvif = c.onvif_username.map(|u| (u, onvif_password));
    let mut open = |field: &str, address: &Secret| {
        stream(address, credentials.clone(), c.transport)
            .map_err(|e| problems.push(format!("{who}: {field} {e}")))
            .ok()
    };
    let main = open("main", &c.main);
    let sub = c.sub.as_ref().map(|s| open("sub", s));
    let detect = detect.camera(c.detect, who, problems);
    let asked_at = |port| {
        main.as_ref().map(|main| Turning {
            host: main.url.host_str().unwrap_or_default().to_owned(),
            port,
            credentials: onvif.clone().or_else(|| main.credentials.clone()),
        })
    };
    let turning = c.ptz_port.and_then(asked_at);
    let events_port = c.own_events_port.or(c.ptz_port).unwrap_or(80);
    let own_events = Some(c.own_events).filter(|wanted| !wanted.is_empty());
    let own_events = own_events
        .zip(asked_at(events_port))
        .map(|(wanted, at)| OwnEvents { at, wanted });
    // Cameras with one stream use the plain name for it, as the live view does.
    let full = match &sub {
        Some(_) => Camera::full(&c.name),
        None => c.name.clone(),
    };
    let main = main.map(|s| s.relay(api, &full));
    let sub = sub.map(|s| s.map(|s| s.relay(api, &c.name)));
    Some(Camera {
        title: c.title.unwrap_or_else(|| c.name.clone()),
        name: c.name,
        groups: c.group.map(Groups::names).unwrap_or_default(),
        main: main?,
        sub: match sub {
            Some(sub) => Some(sub?),
            None => None,
        },
        detect: detect.filter(|_| c.sub.is_some()),
        turning,
        own_events,
        sound: c.sound,
        keep: KeepRules {
            all: c.keep_days,
            motion: c.keep_motion_days,
            events: c.keep_events_days,
        },
    })
}

/// What `%20` and the like in an address stand for.
pub fn decode(text: &str) -> String {
    // `form_urlencoded` turns '+' into a space, which is wrong in this place.
    let query = format!("x={}", text.replace('+', "%2B").replace('&', "%26"));
    url::form_urlencoded::parse(query.as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

fn stream(
    address: &Secret,
    credentials: Option<(String, Secret)>,
    transport: Transport,
) -> Result<Stream, String> {
    let example = "must be an address like rtsp://192.168.1.10:554/stream1";
    let mut url = Url::parse(address.reveal()).map_err(|_| example.to_owned())?;
    let relayed = RELAYED.contains(&url.scheme());
    if !receives(url.scheme()) || url.host_str().is_none_or(str::is_empty) {
        return Err(example.to_owned());
    }
    // Orders to go2rtc would follow it.
    if relayed && url.fragment().is_some() {
        return Err("must not contain #".into());
    }
    let mut credentials = credentials;
    if !url.username().is_empty() || url.password().is_some() {
        if credentials.is_some() {
            return Err("contains a login, but username is set as well; use one of them".into());
        }
        credentials = Some((
            decode(url.username()),
            Secret::new(decode(url.password().unwrap_or_default())),
        ));
        let cleared = url.set_username("").and_then(|()| url.set_password(None));
        cleared.map_err(|()| example.to_owned())?;
    }
    Ok(Stream {
        url,
        credentials,
        transport,
        relayed: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[storage]\nrecordings='/rec'\ndata='/data'\n";

    fn parse(text: &str) -> Result<Config, Problems> {
        Config::parse(&format!("{HEAD}{text}"), |name| {
            (name == "CAM_PASSWORD").then(|| "from-env".to_owned())
        })
    }

    fn problem(text: &str) -> String {
        parse(text).unwrap_err().to_string()
    }

    #[test]
    fn defaults_are_safe() {
        let c = parse("[[camera]]\nname='gate'\nmain='rtsp://10.0.0.1/main'").unwrap();
        assert!(c.api.listen.ip().is_loopback());
        assert_eq!(c.api.go2rtc.as_str(), "http://127.0.0.1:1984/");
        assert_eq!(c.cameras[0].title, "gate");
        assert_eq!(c.cameras[0].main.transport, Transport::Tcp);
    }

    #[test]
    fn credentials_leave_the_address_and_debug_output() {
        let c = parse(
            "[[camera]]\nname='a'\nmain='rtsp://us%40er:p%23a+ss@10.0.0.1/main?password=hunter2'\n\
             [[camera]]\nname='b'\nmain='rtsp://10.0.0.2/'\nusername='u'\npassword_env='CAM_PASSWORD'",
        )
        .unwrap();
        let (user, password) = c.cameras[0].main.credentials.clone().unwrap();
        assert_eq!((user.as_str(), password.reveal()), ("us@er", "p#a+ss"));
        assert!(!c.cameras[0].main.url.as_str().contains('@'));
        assert_eq!(
            c.cameras[1].main.credentials.as_ref().unwrap().1.reveal(),
            "from-env"
        );
        let debug = format!("{c:?}");
        for secret in ["p#a", "p%23a", "hunter2", "from-env"] {
            assert!(!debug.contains(secret), "{secret} in {debug}");
        }
        let full = c.cameras[0].main.url_with_credentials();
        let back = Url::parse(full.reveal()).unwrap();
        assert_eq!(decode(back.password().unwrap()), "p#a+ss");
    }

    #[test]
    fn redacts_messages_of_libraries() {
        let c = parse("[[camera]]\nname='a'\nmain='rtsp://u:p%23w@h/x?user=u&password=q'").unwrap();
        let message = c.cameras[0]
            .main
            .redact("rtsp://h/x?user=u&password=q p#w p%23w");
        assert_eq!(message, "rtsp://h/x?[hidden] [hidden] [hidden]");
    }

    #[test]
    fn errors_never_contain_the_password() {
        for text in [
            "[[camera]]\nname='a'\nmain='rtsp://10.0.0.1/'\nusername='u'\npassword='hunter2",
            "[[camera]]\nname='a'\nmain='rtsp://10.0.0.1/'\nusername='u'\npassword=['hunter2']",
            "[[camera]]\nname='a'\nmain='ftp://u:hunter2@10.0.0.1/'",
            "[[camera]]\nname='a'\nmain='rtsp://u:hunter2@:x/'",
            "[[camera]]\nname='a'\nmain='rtsp://u:hunter2@h/'\nusername='u'",
            "[[camera]]\nname='a'\nmain='rtsp://h/'\ntransport='hunter2'",
            "[[camera]]\nname='a'\nmain='rtsp://h/'\nenabled='hunter2'",
            "[[api.user]]\nname='x'\npassword_hash='hunter2'\n[[camera]]\nname='a'\nmain='rtsp://h/'",
        ] {
            let message = problem(text);
            assert!(!message.contains("hunter2"), "{message}");
        }
    }

    #[test]
    fn reports_all_problems_at_once() {
        let message = problem(
            "min_free_gb=0\n[api]\nlisten='0.0.0.0:80'\n\
             [[camera]]\nname='brána'\nmain='rtsp://h/'\n\
             [[camera]]\nname='a'\nmain='rtsp://h/'\npassword_env='NOPE'\n\
             [[camera]]\nname='A'\nmain='nonsense'\n",
        );
        for part in [
            "min_free_gb must be",
            "needs a login",
            "letters without accents",
            "NOPE is not set",
            "needs a username",
            "used twice",
            "must be an address like",
        ] {
            assert!(message.contains(part), "{part} missing in {message}");
        }
    }

    #[test]
    fn syntax_errors_name_the_line() {
        assert!(
            problem("[[camera]]\nname='a'\nmian='rtsp://h/'").contains("line 6: unknown field")
        );
        // Cameras can be added on the web later.
        assert!(parse("").unwrap().cameras.is_empty());
    }

    #[test]
    fn names_cannot_escape_the_recording_directory() {
        for name in ["", "..", "a/b", "a b", "-x", "a.b", "č"] {
            assert!(!valid_name(name), "{name}");
        }
        assert!(valid_name("backYard"));
    }

    #[test]
    fn disabled_cameras_are_checked_but_left_out() {
        let c = parse(
            "[[camera]]\nname='a'\nmain='rtsp://h/'\nenabled=false\n[[camera]]\nname='b'\nmain='rtsp://h/'",
        )
        .unwrap();
        assert_eq!(c.cameras.len(), 1);
        assert!(problem("[[camera]]\nname='a'\nmain='x'\nenabled=false").contains("main must be"));
    }

    #[test]
    fn cameras_are_asked_for_their_own_events_if_somebody_wants_them() {
        let c = |more: &str| {
            let text = format!("[[camera]]\nname='a'\nmain='rtsp://u:p@10.0.0.1/s'\n{more}");
            parse(&text).map(|c| c.cameras[0].own_events.clone())
        };
        for none in ["", "own_events=[]", "own_events_port=8000"] {
            assert_eq!(c(none).unwrap(), None, "{none}");
        }
        let port = |more: &str| {
            let all = c(&format!("own_events=['person','doorbell']\n{more}")).unwrap();
            let all = all.unwrap();
            assert_eq!(all.at.host, "10.0.0.1");
            assert!(all.at.credentials.is_some());
            let wanted: Vec<_> = all.wanted.into_iter().collect();
            assert_eq!(wanted, [OwnEvent::Doorbell, OwnEvent::Person]);
            all.at.port
        };
        assert_eq!(port(""), 80);
        assert_eq!(port("ptz_port=8000"), 8000);
        assert_eq!(port("ptz_port=8000\nown_events_port=2020"), 2020);
        assert!(c("own_events=['ghost']").is_err());
        let login = |more: &str| {
            let all = c(&format!("own_events=['doorbell']\n{more}")).unwrap();
            let (user, password) = all.unwrap().at.credentials.unwrap();
            (user, password.reveal().to_owned())
        };
        assert_eq!(login(""), ("u".into(), "p".into()));
        let own = "onvif_username='o'\nonvif_password='q'";
        assert_eq!(login(own), ("o".into(), "q".into()));
        assert!(c("onvif_password='secret'").is_err_and(|e| !e.to_string().contains("secret")));
    }

    #[test]
    fn streams_that_are_not_rtsp_go_through_go2rtc() {
        let c = parse(
            "[[camera]]\nname='a'\nmain='rtmp://10.0.0.1/live?key=abc'\nsub='rtsp://10.0.0.1/s'\n\
             username='u'\npassword='p#w'\nptz_port=8000\n\
             [[camera]]\nname='b'\nmain='http://u:pw@10.0.0.2/b.m3u8'",
        )
        .unwrap();
        let (a, b) = (&c.cameras[0], &c.cameras[1]);
        assert_eq!(a.main.url.as_str(), "rtsp://127.0.0.1:11984/a.main");
        assert_eq!(b.main.url.as_str(), "rtsp://127.0.0.1:11984/b");
        assert!(a.main.credentials.is_none() && b.main.credentials.is_none());
        assert_eq!(a.sub.as_ref().unwrap().url.as_str(), "rtsp://10.0.0.1/s");
        let address = |s: &Stream| s.url_with_credentials().reveal().to_owned();
        assert_eq!(address(&a.main), "rtmp://u:p%23w@10.0.0.1/live?key=abc");
        assert_eq!(address(&b.main), "http://u:pw@10.0.0.2/b.m3u8");
        assert_eq!(format!("{:?}", a.main), "stream at 10.0.0.1");
        assert_eq!(a.main.redact("no key=abc p#w"), "no [hidden] [hidden]");

        let turning = a.turning.as_ref().unwrap();
        assert_eq!((turning.host.as_str(), turning.port), ("10.0.0.1", 8000));
        assert!(turning.credentials.is_some() && b.turning.is_none());
        for bad in [
            "exec:rm",
            "ffmpeg:x",
            "echo:x",
            "file:///etc/passwd",
            "http://h/#header=x",
        ] {
            problem(&format!("[[camera]]\nname='a'\nmain='{bad}'"));
        }
    }

    #[test]
    fn cameras_take_over_detection_settings() {
        let c = parse(
            "[detect]\nobjects=['person','car']\nmin_score=0.5\nmin_scores={car=0.7}\n\
             [[camera]]\nname='a'\nmain='rtsp://h/'\nsub='rtsp://h/2'\n\
             [[camera]]\nname='b'\nmain='rtsp://h/'\nsub='rtsp://h/2'\n\
             detect={objects=['dog','person'],min_scores={dog=0.4},masks=[[[0,0],[1,0],[1,0.1]]]}\n\
             [[camera]]\nname='c'\nmain='rtsp://h/'\n\
             [[camera]]\nname='d'\nmain='rtsp://h/'\nsub='rtsp://h/2'\ndetect={enabled=false}",
        )
        .unwrap();
        let objects = |i: usize| c.cameras[i].detect.as_ref().map(|d| d.objects.clone());
        let expected = [(Object::Person, Some(0.5)), (Object::Car, Some(0.7))];
        assert_eq!(objects(0), Some(expected.into()));
        let expected = [(Object::Dog, Some(0.4)), (Object::Person, Some(0.5))];
        assert_eq!(objects(1), Some(expected.into()));
        assert_eq!(c.cameras[1].detect.as_ref().unwrap().masks.len(), 1);
        // Without a substream or when switched off there is no detection.
        assert_eq!((objects(2), objects(3)), (None, None));
    }

    #[test]
    fn wrong_detection_settings_are_explained() {
        let message = problem(
            "[detect]\nfps=0\n[[camera]]\nname='a'\nmain='rtsp://h/'\nsub='rtsp://h/'\n\
             detect={min_score=60,only_zones=true,masks=[[[0,0],[640,0],[640,480]]]}",
        );
        for part in [
            "detect: fps",
            "scores must be",
            "needs at least one zone",
            "from 0 to 1",
        ] {
            assert!(message.contains(part), "{part} missing in {message}");
        }
        let message =
            problem("[detect]\nobjects=['dragon']\n[[camera]]\nname='a'\nmain='rtsp://h/'");
        assert!(message.contains("`person`"), "{message}");
    }

    #[test]
    fn the_language_model_has_a_plain_address() {
        let with = |server: &str| {
            let text =
                format!("[describe]\nserver={server:?}\n[[camera]]\nname='a'\nmain='rtsp://h/'");
            parse(&text).map(|c| c.describe.unwrap().server)
        };
        for good in [
            "http://127.0.0.1:8081",
            "http://127.0.0.1:8081/",
            "http://127.0.0.1:8081/v1",
        ] {
            assert_eq!(with(good).unwrap(), "http://127.0.0.1:8081");
        }
        assert_eq!(with("http://[::1]:80/").unwrap(), "http://[::1]");
        for bad in [
            "",
            "localhost:8081",
            "https://h",
            "http://u:hunter2@h",
            "http://h/x",
            "http://h/?key=hunter2",
        ] {
            let problems = with(bad).unwrap_err().to_string();
            assert!(problems.contains("describe: server"), "{bad}");
            assert!(!problems.contains("hunter2"));
        }
    }

    #[test]
    fn example_file_is_valid() {
        let example = include_str!("../../../nvr.example.toml");
        assert_eq!(Config::parse(example, |_| None).unwrap().cameras.len(), 1);
    }

    #[test]
    fn example_of_detection_is_valid() {
        let example = include_str!("../../../nvr.example.toml");
        // Everything that is commented out below the headings of detection.
        let mut inside = false;
        let mut config = String::new();
        for line in example.lines() {
            if line.trim_start_matches("# ").starts_with('[') {
                inside = line.contains("detect]");
            }
            inside &= !line.is_empty();
            let bare = line.strip_prefix("# ").filter(|_| inside);
            config += bare.unwrap_or(line);
            config += "\n";
        }
        config = config.replace("enabled = false\n", "");
        let config = Config::parse(&config, |_| None).unwrap();
        let detect = config.cameras[0].detect.as_ref().unwrap();
        assert_eq!(detect.objects[&Object::Dog], Some(0.7));
        assert_eq!((detect.masks.len(), detect.zones.len()), (1, 1));
        assert!(detect.ignores(Object::Car, 0.2, 0.8));
        assert!(!detect.ignores(Object::Dog, 0.2, 0.8));
    }
}
