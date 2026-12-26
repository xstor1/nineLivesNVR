//! HTTP interface and web server.
//!
//! Reads the databases of the recorder and the analysis and never writes to them; only exports are
//! written here. Everything may fail or restart without any effect on recording.

mod backup;
mod bookmarks;
mod clip;
mod code;
mod daily;
mod database;
mod exports;
mod found;
mod home;
mod keys;
mod links;
mod live;
mod log;
mod login;
mod metrics;
mod mode;
mod notices;
mod order;
mod own_events;
mod passkey;
mod people;
mod picture;
mod playlist;
mod question;
mod seen;
mod settings;
mod still;
mod storage;
mod summary;
mod system;
mod turning;
mod update;

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path as FilePath, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use axum::body::Body;
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, RawPathParams, Request, State,
    WebSocketUpgrade,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use config::{Camera, Config, Object, Watch};
use database::Database;
use events::{Deed, DetectState, Events};
use index::{CameraStatus, Index, Segment};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};
use tracing::{info, warn};

pub use live::{go2rtc_config, go2rtc_key};
pub use login::hash_password;
pub use settings::Place;

use code::Checked;
use keys::{Keys, Sent};
use login::{Logins, Sight};
use order::Order;

/// Without a sign of life for this long, the recorder counts as stopped.
const HEARTBEAT_MS: i64 = 10_000;
const DAY_MS: i64 = 86_400_000;
const MAX_PLAYLIST_MS: i64 = DAY_MS + 3_600_000;
const MAX_RANGES_MS: i64 = 32 * DAY_MS;
const MAX_LIVE: usize = 128;
/// Of these, programs leave some to people. One that forgets to close its videos would
/// otherwise take them all.
const FOR_PEOPLE: usize = 96;

struct App {
    /// Everything in it can change at any time.
    config: RwLock<Arc<Config>>,
    place: Place,
    /// Held while somebody changes the cameras.
    changing: tokio::sync::Mutex<()>,
    /// The analysis makes one picture at a time.
    picture: tokio::sync::Mutex<()>,
    trials: Semaphore,
    logins: Logins,
    /// The network can ask, whatever the settings say since the start.
    reachable: bool,
    /// One password at a time: checking is expensive and guessing must be slow.
    login_queue: Arc<Semaphore>,
    /// How many logins of one device wait for that.
    logging_in: Mutex<HashMap<IpAddr, usize>>,
    /// Who has the password right and has not sent a code yet.
    halfway: Mutex<HashMap<Whom, events::Entry>>,
    live: Arc<Semaphore>,
    index: Arc<Database<Index>>,
    people: Arc<Database<events::People>>,
    bookmarks: Arc<Database<events::Bookmarks>>,
    keys: Arc<Keys>,
    links: links::Links,
    entries: Arc<Database<events::Log>>,
    log: log::Log,
    /// The same again for adding up, which takes longer.
    disk: Arc<Database<Index>>,
    usage: storage::Known,
    events: Arc<Database<Events>>,
    /// The same again: searching takes longer and nothing else should wait.
    search: Arc<Database<Events>>,
    /// Many questions at once would take the threads that everything else needs.
    questions: Arc<Semaphore>,
    /// Preparing clips reads all over the disk that the recorder writes to.
    clips: Arc<Semaphore>,
    pace: clip::Pace,
    /// Of what is read by links.
    shared_pace: clip::Pace,
    exports: exports::Exports,
    copies: Arc<copies::State>,
    backup: backup::State,
    notices: notices::Notices,
    summaries: summary::Summaries,
    seen: seen::Seen,
    challenges: passkey::Challenges,
    mode: mode::Kept,
    home: home::Home,
    turners: turning::Turners,
    listeners: own_events::Listeners,
    system: system::System,
}

type Shared = Arc<App>;

impl App {
    fn halfway(&self) -> MutexGuard<'_, HashMap<Whom, events::Entry>> {
        self.halfway.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn logging_in(&self) -> MutexGuard<'_, HashMap<IpAddr, usize>> {
        self.logging_in
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
    fn config(&self) -> Arc<Config> {
        let known = self.config.read();
        known.unwrap_or_else(PoisonError::into_inner).clone()
    }
    /// What the sender of a request may see, a person or a program.
    fn sight(&self, headers: &HeaderMap) -> Sight {
        match self.keys.of(headers) {
            Sent::Nothing => self.logins.sight(headers),
            Sent::Unknown => Sight::only(Some(Vec::new())),
            Sent::Known(key) => key.sight(),
        }
    }
    fn note(&self, entry: events::Entry) {
        if self.config().api.log_days > 0 {
            self.log.note(entry);
        }
    }
    fn cameras(&self) -> Arc<[Camera]> {
        self.config().cameras.clone()
    }
    fn set_config(&self, config: Config) {
        let known = self.config.write();
        *known.unwrap_or_else(PoisonError::into_inner) = Arc::new(config);
    }
}

/// An error for the browser. Details stay in the log of the server.
struct Failure(StatusCode, &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

const NOT_FOUND: Failure = Failure(StatusCode::NOT_FOUND, "not found");
const INTERNAL: Failure = Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal error");

fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

async fn guard(State(app): State<Shared>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let params = RawPathParams::from_request_parts(&mut parts, &()).await;
    let mut request = Request::from_parts(parts, body);
    let path = request.uri().path();
    // Whoever has a link needs nothing else.
    let open = !path.starts_with("/api/")
        || path.starts_with("/api/shared/")
        || matches!(path, "/api/session" | "/api/login" | "/api/login/passkey");
    let key = app.keys.of(request.headers());
    let sight = app.sight(request.headers());
    // Home and away belong to no camera. What a key may do there is asked before.
    let everywhere = matches!(key, Sent::Known(_)) && path == "/api/mode";
    // Asked last, because it may need a database.
    let hidden = async |path: String| match open || everywhere {
        true => None,
        false => within(&app, &sight, &path).await.err(),
    };
    let mut response = if !login::acceptable(request.headers(), app.logins.required()) {
        Failure(StatusCode::FORBIDDEN, "wrong address").into_response()
    } else if !open && matches!(key, Sent::Unknown) {
        Failure(StatusCode::UNAUTHORIZED, "this key is not known").into_response()
    } else if !open
        && let Sent::Known(key) = &key
        && !key.may(request.method(), path)
    {
        Failure(StatusCode::FORBIDDEN, "this key does not allow that").into_response()
    } else if !open
        && matches!(key, Sent::Nothing)
        && app.logins.required()
        && app.logins.user(request.headers()).is_none()
    {
        Failure(StatusCode::UNAUTHORIZED, "login required").into_response()
    } else if matches!(key, Sent::Nothing)
        && !allowed(&request)
        && app.logins.only_watches(request.headers())
    {
        Failure(
            StatusCode::FORBIDDEN,
            "only for people who may change things",
        )
        .into_response()
    } else if let Some(failure) = hidden(request.uri().path().to_owned()).await {
        failure.into_response()
    } else {
        if let Sent::Known(key) = &key {
            app.keys.used(&key.name);
        }
        request.extensions_mut().insert(sight.clone());
        let told = log::Told::default();
        request.extensions_mut().insert(told.clone());
        let mut deed = params.ok().and_then(|p| log::deed(&request, &p));
        if let Some(entry) = &mut deed {
            entry.device = request.extensions().get().map(device);
            (entry.who, entry.program) = match key {
                Sent::Known(key) => (Some(key.name), true),
                _ => (app.logins.user(request.headers()), false),
            };
        }
        let response = next.run(request).await;
        if let Some(entry) = deed {
            log::finish(&app, entry, &told, response.status());
        }
        response
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; media-src 'self' blob:; worker-src 'self' blob:; \
             img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-cache"));
    response
}

/// What people may do who only watch. Everything new is forbidden to them until
/// it is listed here.
fn allowed(request: &Request) -> bool {
    let path = request.uri().path();
    match *request.method() {
        Method::GET | Method::HEAD => !path.starts_with("/api/settings"),
        // Comparing a picture is a question, only too long for an address.
        _ => {
            matches!(
                path,
                "/api/login"
                    | "/api/login/passkey"
                    | "/api/logout"
                    | "/api/seen"
                    | "/api/events/alike"
            ) || path.starts_with("/api/passkeys")
        }
    }
}

/// What people may ask for who see only some cameras. As above, everything new is
/// hidden from them until it is listed here. Answers about several cameras contain
/// only theirs, see [`Sight`].
///
/// Paths are compared as they were sent. Whoever writes them in another way than the
/// page is refused.
async fn within(app: &Shared, sight: &Sight, path: &str) -> Result<(), Failure> {
    if sight.all() {
        return Ok(());
    }
    let parts: Vec<_> = path.split('/').skip(2).collect();
    let camera = match parts.as_slice() {
        [
            "login" | "logout" | "session" | "cameras" | "seen" | "people" | "exports" | "activity"
            | "summary",
        ]
        | ["events"]
        | ["events", "marks" | "alike"]
        | ["bookmarks"]
        // Everybody's own.
        | ["passkeys", ..] => return Ok(()),
        ["cameras", camera, _, ..] => Some((*camera).to_owned()),
        ["events", id, ..] => {
            let id: i64 = id.parse().map_err(|_| NOT_FOUND)?;
            let event = app.events.query(move |db| db.get(id)).await?;
            event.map(|e| e.camera)
        }
        ["exports", id, ..] => exports::camera(app, id).await,
        ["bookmarks", id] => bookmarks::camera(app, id).await,
        _ => {
            return Err(Failure(
                StatusCode::FORBIDDEN,
                "only for people who may see all cameras",
            ));
        }
    };
    // As if there were no such camera.
    let seen = camera.is_some_and(|c| sight.sees(&c));
    seen.then_some(()).ok_or(NOT_FOUND)
}

async fn session(State(app): State<Shared>, headers: HeaderMap) -> impl IntoResponse {
    Json(json!({
        "app": config::TITLE,
        "login_required": app.logins.required(),
        "user": app.logins.user(&headers),
        "watches": app.logins.only_watches(&headers),
        "passkeys": app.logins.passkeys.any(),
        "limited": app.logins.required() && !app.logins.sight(&headers).all(),
    }))
}

/// Lets people add the page to the home screen. Made here because of the name.
async fn manifest() -> impl IntoResponse {
    let manifest = json!({
        "name": config::TITLE,
        "short_name": config::TITLE,
        "id": "/",
        "start_url": "/",
        "display": "standalone",
        "background_color": "#111113",
        "theme_color": "#111113",
        "icons": [
            { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any" },
            { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable" },
            { "src": "/icon-180.png", "sizes": "180x180", "type": "image/png" },
        ],
    });
    let kind = [(header::CONTENT_TYPE, "application/manifest+json")];
    (kind, manifest.to_string())
}

#[derive(Deserialize)]
struct Credentials {
    name: String,
    password: config::Secret,
    /// From the phone, for people who have set that up.
    code: Option<String>,
}

type Connection = Option<Extension<ConnectInfo<SocketAddr>>>;

/// The address of who asks, as it is noted.
fn device(ConnectInfo(peer): &ConnectInfo<SocketAddr>) -> String {
    peer.ip().to_canonical().to_string()
}

/// So many logins of one device may wait. With more it could take all turns, and
/// nobody else would get in.
const MOST_LOGINS: usize = 3;
/// So long takes a wrong password or code.
const WRONG_COSTS: Duration = Duration::from_secs(1);

/// A login that waits or is being checked.
struct LoggingIn {
    app: Shared,
    from: Option<IpAddr>,
}

impl LoggingIn {
    fn begin(app: &Shared, connection: &Connection) -> Option<Self> {
        let from = connection.as_ref();
        let from = from.map(|Extension(ConnectInfo(peer))| peer.ip().to_canonical());
        if let Some(from) = from {
            let mut all = app.logging_in();
            let count = all.entry(from).or_default();
            if *count >= MOST_LOGINS {
                return None;
            }
            *count += 1;
        }
        let app = app.clone();
        Some(Self { app, from })
    }
}

impl Drop for LoggingIn {
    fn drop(&mut self) {
        let Some(from) = self.from else { return };
        let mut all = self.app.logging_in();
        if let Some(count) = all.get_mut(&from) {
            *count -= 1;
            if *count == 0 {
                all.remove(&from);
            }
        }
    }
}

/// Checks one password at a time, because that is made expensive on purpose. A
/// wrong one costs a second more.
async fn check_password(
    app: &Shared,
    connection: &Connection,
    name: String,
    password: config::Secret,
    code: Option<String>,
) -> Checked {
    let Some(place) = LoggingIn::begin(app, connection) else {
        return Checked::TooMany;
    };
    let turn = app.login_queue.clone().acquire_owned();
    let turn = tokio::time::timeout(Duration::from_secs(10), turn).await;
    let Ok(Ok(turn)) = turn else {
        return Checked::TooMany;
    };
    let app = app.clone();
    // The turn belongs to the work: who hangs up early does not get another one.
    let check = move || {
        let _turn = (turn, place);
        let checked = app.logins.check(&name, password.reveal(), code.as_deref());
        if matches!(checked, Checked::Wrong | Checked::WrongCode | Checked::Rest) {
            warn!("refused a login");
            std::thread::sleep(WRONG_COSTS);
        }
        checked
    };
    let checked = tokio::task::spawn_blocking(check).await;
    checked.unwrap_or(Checked::Wrong)
}

fn login_entry(
    app: &App,
    connection: &Connection,
    name: &str,
    kind: Deed,
    what: &str,
) -> events::Entry {
    let mut entry = events::Entry::new(kind, now_ms());
    // Some type the password into the wrong field.
    entry.who = app.logins.knows(name).then(|| name.to_owned());
    entry.device = connection.as_ref().map(|Extension(c)| device(c));
    what.clone_into(&mut entry.what);
    entry
}

/// So long somebody may look for the phone, before it is noted that no code came.
const HALFWAY: Duration = Duration::from_secs(300);

/// Name and device.
type Whom = (Option<String>, Option<String>);

fn whom(entry: &events::Entry) -> Whom {
    (entry.who.clone(), entry.device.clone())
}

/// Who knows the password and has sent no code. That is every login for a moment, and
/// it is worth a line only if nothing follows.
fn halfway(app: &Shared, entry: events::Entry) {
    let (key, begun) = (whom(&entry), entry.start_ms);
    let mut all = app.halfway();
    if all.contains_key(&key) {
        return;
    }
    all.insert(key.clone(), entry);
    drop(all);
    let app = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(HALFWAY).await;
        give_up(&app, &key, begun);
    });
}

fn give_up(app: &App, key: &Whom, begun: i64) {
    let mut all = app.halfway();
    let same = all.get(key).is_some_and(|e| e.start_ms == begun);
    let entry = if same { all.remove(key) } else { None };
    drop(all);
    if let Some(entry) = entry {
        app.note(entry);
    }
}

async fn log_in(
    State(app): State<Shared>,
    connection: Connection,
    Json(given): Json<Credentials>,
) -> Result<Response, Failure> {
    // Goes on without the sender. Otherwise who hangs up early could try codes without
    // a line in the log.
    let work = tokio::spawn(check_login(app, connection, given));
    work.await.unwrap_or(Err(INTERNAL))
}

async fn check_login(
    app: Shared,
    connection: Connection,
    given: Credentials,
) -> Result<Response, Failure> {
    const WRONG: Failure = Failure(StatusCode::UNAUTHORIZED, "wrong name or password");
    let name = given.name.clone();
    let proof = app.logins.proof(&name);
    let note = |kind, what: &str| {
        let entry = login_entry(&app, &connection, &name, kind, what);
        // A wrong password says nothing about who has had the right one.
        if kind == Deed::Login || !what.is_empty() {
            app.halfway().remove(&whom(&entry));
        }
        app.note(entry);
    };
    match check_password(&app, &connection, given.name, given.password, given.code).await {
        Checked::Right => {}
        Checked::Wrong => {
            note(Deed::Refused, "");
            return Err(WRONG);
        }
        Checked::NeedsCode => {
            let entry = login_entry(&app, &connection, &name, Deed::Refused, "no code");
            halfway(&app, entry);
            let text = "the code from the phone is needed";
            return Err(Failure(StatusCode::PRECONDITION_REQUIRED, text));
        }
        Checked::WrongCode => {
            note(Deed::Refused, "code");
            return Err(Failure(StatusCode::UNAUTHORIZED, "wrong code"));
        }
        Checked::Rest => {
            note(Deed::Refused, "code");
            return Err(Failure(StatusCode::LOCKED, "too many wrong codes"));
        }
        Checked::TooMany => {
            return Err(Failure(StatusCode::TOO_MANY_REQUESTS, "too many attempts"));
        }
    }
    let (logins, who) = (app.clone(), name.clone());
    let open = move || logins.logins.open_as(&who, proof.as_ref());
    let cookie = tokio::task::spawn_blocking(open).await;
    // The password was changed while it was checked.
    let Some(cookie) = cookie.ok().and_then(Result::ok) else {
        note(Deed::Refused, "");
        return Err(WRONG);
    };
    note(Deed::Login, "");
    Ok(([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response())
}

async fn log_out(
    State(app): State<Shared>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Failure> {
    let close = tokio::task::spawn_blocking(move || app.logins.close(&headers));
    let cookie = close.await.map_err(|_| INTERNAL)?;
    Ok(([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT))
}

#[derive(Serialize)]
struct CameraInfo {
    name: String,
    title: String,
    groups: Vec<String>,
    turns: bool,
    /// Sound is recorded and can be heard.
    sound: bool,
    #[serde(flatten)]
    seen: Seen,
    /// `None` if the camera is not meant to be analysed.
    detect: Option<Detect>,
    /// `None` if nobody wants to know what the camera notices itself.
    own_events: Option<own_events::Listening>,
}

#[derive(Serialize)]
struct Detect {
    state: DetectState,
    error: Option<String>,
    zones: Vec<String>,
    /// Whether any of them measures how fast something drives.
    speeds: bool,
    /// What is looked for.
    objects: Vec<Object>,
    motion_ms: i64,
    /// What it sees right now.
    present: Vec<Object>,
    /// Since when it has shown something else than usual, as if covered or turned.
    unusual_ms: Option<i64>,
}

/// What the index knows about a camera.
#[derive(Serialize, Default, Clone)]
struct Seen {
    #[serde(flatten)]
    status: CameraStatus,
    /// Start of the oldest and end of the newest recording.
    oldest_ms: Option<i64>,
    newest_ms: Option<i64>,
}

fn seen(index: &Index, camera: &str) -> index::Result<Seen> {
    Ok(Seen {
        status: index.camera_status(camera)?.unwrap_or_default(),
        oldest_ms: index
            .oldest(Some(camera), None, 1)?
            .first()
            .map(|s| s.start_ms),
        newest_ms: index.latest(camera, 1)?.first().map(Segment::end_ms),
    })
}

async fn cameras(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Failure> {
    let known = app.cameras();
    let known: Vec<_> = known.iter().filter(|c| sight.sees(&c.name)).collect();
    let names: Vec<_> = known.iter().map(|c| c.name.clone()).collect();
    let result = app.index.query(move |index| {
        let cameras: Vec<_> = names
            .iter()
            .map(|n| seen(index, n))
            .collect::<index::Result<_>>()?;
        Ok((index.recorder_status()?.unwrap_or_default(), cameras))
    });
    // Without an index the recorder has never run. The page works nevertheless.
    let (recorder, seen) = result.await.unwrap_or_default();
    let analysed = app.config().detect.enabled;
    let status = async || {
        // The same holds for the analysis, which is also optional.
        let known = app.events.query(|db| Ok((db.status()?, db.present()?)));
        known.await.unwrap_or_default()
    };
    let ((analyzer, mut detects), present) = if analysed {
        status().await
    } else {
        Default::default()
    };
    let running = now_ms() - analyzer.heartbeat_ms < HEARTBEAT_MS;
    // If the analysis died, nobody ended its events.
    let present = if running { present } else { Vec::new() };
    // The computer works for all cameras, so its state tells of the hidden ones, too.
    let all = sight.all();
    // Only who can start the update has to know of it.
    let updates = all
        && !app.logins.only_watches(&headers)
        && matches!(app.keys.of(&headers), keys::Sent::Nothing);
    let error = |e: Option<String>| match e {
        Some(_) if !all => Some("Something does not work as it should".to_owned()),
        e => e,
    };
    let analyzer = analysed.then(|| {
        json!({
            "running": running,
            "seen_ms": analyzer.heartbeat_ms,
            "error": error(analyzer.error),
            "search": analyzer.search.ready && analyzer.search.error.is_none(),
            "search_waiting": all.then_some(analyzer.search.waiting),
            "faces": app.config().recognise.faces,
            "pets": app.config().recognise.pets,
            "plates": app.config().recognise.plates,
            "describe": app.config().describe.as_ref().map(|_| analyzer.describe.error.is_none()),
        })
    });
    let records = now_ms() - recorder.heartbeat_ms < HEARTBEAT_MS;
    // Pictures that arrive but cannot be written are no recording.
    let recorded = seen.iter().filter(|s| {
        records && s.status.state == index::State::Recording && s.status.error.is_none()
    });
    let recorded = recorded.count();
    let cameras: Vec<_> = known
        .iter()
        .enumerate()
        .map(|(i, c)| CameraInfo {
            name: c.name.clone(),
            title: c.title.clone(),
            groups: c.groups.clone(),
            turns: c.turning.is_some(),
            sound: c.sound,
            seen: seen.get(i).cloned().unwrap_or_default(),
            own_events: (c.own_events.as_ref()).map(|_| app.listeners.of(&c.name)),
            detect: c.detect.as_ref().filter(|_| analysed).map(|d| {
                let status = detects.remove(&c.name).unwrap_or_default();
                Detect {
                    state: status.state,
                    error: status.error,
                    zones: d.zones.iter().map(|z| z.name.clone()).collect(),
                    speeds: d.zones.iter().any(|z| z.size_m.is_some()),
                    objects: d.objects.keys().copied().collect(),
                    motion_ms: status.motion_ms,
                    unusual_ms: status.unusual_ms.filter(|_| c.watches_view()),
                    present: present
                        .iter()
                        .filter(|(camera, _)| *camera == c.name)
                        .map(|(_, object)| *object)
                        .collect(),
                }
            }),
        })
        .collect();
    Ok(Json(json!({
        "now_ms": now_ms(),
        // The commit, if the installer told it. There are no other versions.
        "version": std::env::var("NVR_BUILD").ok().filter(|b| !b.is_empty()),
        "update": updates.then(|| update::newer(app.place.update.as_deref())),
        "recorded": recorded,
        "recorder": {
            "running": records,
            "started_ms": recorder.started_ms,
            "seen_ms": recorder.heartbeat_ms,
            "free_bytes": all.then_some(recorder.free_bytes),
            "error": error(recorder.error),
        },
        "analyzer": analyzer,
        "new": seen::new(&app, &headers, &sight).await,
        // Who sees only the garden need not know that nobody is at home.
        "mode": all.then(|| mode::state(&app.config(), &app.mode.now(), app.home.by())),
        "exports": app.exports.enabled(),
        "load": all.then(|| system::load(&app)),
        "cameras": cameras,
    })))
}

#[derive(Deserialize)]
struct Period {
    from: i64,
    to: i64,
}

impl Period {
    fn check(&self, longest: i64) -> Result<(), Failure> {
        let length = self.to.checked_sub(self.from);
        // Dates beyond this are not times but mistakes, and would overflow.
        let sane = self.from >= 0 && self.to < 100_000 * DAY_MS;
        if sane && length.is_some_and(|l| l > 0 && l <= longest) {
            Ok(())
        } else {
            Err(Failure(StatusCode::BAD_REQUEST, "bad period"))
        }
    }
}

/// Recordings of removed cameras stay available, so only the form is checked.
fn check_camera(name: &str) -> Result<(), Failure> {
    config::valid_name(name).then_some(()).ok_or(NOT_FOUND)
}

async fn recordings(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(period): Query<Period>,
) -> Result<impl IntoResponse, Failure> {
    check_camera(&camera)?;
    period.check(MAX_RANGES_MS)?;
    let run = move |index: &Index| index.between(&camera, period.from, period.to);
    let segments = app.index.query(run).await?;
    Ok(Json(json!({
        "ranges": playlist::ranges(&segments),
        "damaged": playlist::damaged(&segments),
    })))
}

async fn hls(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(period): Query<Period>,
) -> Result<impl IntoResponse, Failure> {
    check_camera(&camera)?;
    period.check(MAX_PLAYLIST_MS)?;
    let run = move |index: &Index| index.playable(&camera, period.from, period.to);
    let segments = playlist::alike(playlist::decodable(app.index.query(run).await?));
    if segments.is_empty() {
        return Err(NOT_FOUND);
    }
    let kind = [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")];
    Ok((kind, playlist::hls(&segments)))
}

async fn segment(
    State(app): State<Shared>,
    Path((camera, file)): Path<(String, String)>,
    request: Request,
) -> Result<Response, Failure> {
    check_camera(&camera)?;
    let start = index::start_from_path(FilePath::new(&file)).ok_or(NOT_FOUND)?;
    let path = index::path(&app.config().storage.recordings, &camera, start);
    match ServeFile::new(path).oneshot(request).await {
        Ok(response) => Ok(response.map(Body::new)),
        Err(never) => match never {},
    }
}

#[derive(Deserialize)]
struct Moment {
    at: i64,
}

/// What a camera saw around some time, to look through a recording quickly: the
/// picture its file begins with. It is cut out of the file as it is, a video with
/// a single picture, so nothing is made or stored in advance.
async fn glimpse(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(Moment { at }): Query<Moment>,
) -> Result<Response, Failure> {
    check_camera(&camera)?;
    let period = Period {
        from: at,
        to: at.saturating_add(1),
    };
    period.check(1)?;
    let run = move |index: &Index| index.playable(&camera, period.from, period.to);
    let segments = playlist::decodable(app.index.query(run).await?);
    let first = segments.iter().rfind(|s| s.key).ok_or(NOT_FOUND)?;
    let end = segments.last().map_or(at, Segment::end_ms);
    // The page need not ask again for any time in between.
    let covers = format!("{}-{end}", first.start_ms);
    let path = first.path(&app.config().storage.recordings);
    let cut = move || {
        let file = std::fs::File::open(path)?;
        io::Result::Ok(media::mp4::first_picture(&file)?.map(Order::picture))
    };
    // The oldest recording may be deleted at any moment.
    let picture = tokio::task::spawn_blocking(cut).await.ok();
    let picture = picture.and_then(Result::ok).flatten().ok_or(NOT_FOUND)?;
    let headers = [
        (header::CONTENT_TYPE, "video/mp4"),
        (header::CACHE_CONTROL, "no-store"),
        (HeaderName::from_static("x-covers"), covers.as_str()),
    ];
    Ok((headers, picture).into_response())
}

#[derive(Deserialize)]
struct Picture {
    #[serde(default)]
    full: bool,
}

/// What it takes to show a camera, for as long as it is shown.
struct Seat {
    go2rtc: (url::Url, Option<config::Secret>),
    source: String,
    sound: bool,
    place: tokio::sync::OwnedSemaphorePermit,
    camera: String,
}

async fn seat(app: &Shared, camera: &str, full: bool) -> Result<Seat, Failure> {
    let cameras = app.cameras();
    let camera = cameras.iter().find(|c| c.name == camera);
    let camera = camera.ok_or(NOT_FOUND)?;
    let Ok(place) = app.live.clone().try_acquire_owned() else {
        return Err(Failure(StatusCode::SERVICE_UNAVAILABLE, "too many viewers"));
    };
    let login = live::login(app.place.go2rtc.as_deref()).await;
    Ok(Seat {
        go2rtc: (app.config().api.go2rtc.clone(), login),
        source: live::source(camera, full),
        sound: camera.sound,
        place,
        camera: camera.name.clone(),
    })
}

async fn live_view(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(picture): Query<Picture>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, Failure> {
    let seat = seat(&app, &camera, picture.full).await?;
    let welcome = move || app.sight(&headers).sees(&seat.camera);
    Ok(upgrade
        .max_message_size(16 << 10)
        .on_upgrade(async move |socket| {
            live::relay(socket, seat.go2rtc, seat.source, seat.sound, welcome).await;
            drop(seat.place);
        }))
}

/// Live video for programs that take the address of a file.
async fn live_file(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(picture): Query<Picture>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    if app.live.available_permits() <= FOR_PEOPLE {
        let text = "too many programs watch";
        return Err(Failure(StatusCode::SERVICE_UNAVAILABLE, text));
    }
    let seat = seat(&app, &camera, picture.full).await?;
    let welcome = move || app.sight(&headers).sees(&seat.camera);
    let video = live::endless(seat.go2rtc, seat.source, seat.sound, seat.place, welcome).await;
    let headers = [
        (header::CONTENT_TYPE, "video/mp4"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    match video {
        Ok(video) => Ok((headers, video).into_response()),
        Err(()) => Err(Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "the camera sends nothing right now",
        )),
    }
}

fn router(config: Config, place: Place, web: &FilePath) -> Result<(Router, Shared)> {
    let app = Arc::new(App {
        place,
        changing: tokio::sync::Mutex::default(),
        picture: tokio::sync::Mutex::default(),
        trials: Semaphore::new(settings::MOST_TRIALS),
        logins: Logins::new(
            config.api.user.clone(),
            config.api.https,
            config.storage.sessions_file(),
        )?,
        reachable: !config.api.listen.ip().is_loopback(),
        login_queue: Arc::new(Semaphore::new(1)),
        logging_in: Mutex::default(),
        halfway: Mutex::default(),
        live: Arc::new(Semaphore::new(MAX_LIVE)),
        index: Database::new(config.storage.recorder_db(), Index::open_read_only),
        people: Database::new(config.storage.known_db(), events::People::open_read_only),
        bookmarks: Database::new(
            config.storage.bookmarks_db(),
            events::Bookmarks::open_read_only,
        ),
        keys: Arc::new(Keys::new(config.storage.keys_file())),
        links: links::Links::new(config.storage.links_file()),
        entries: Database::new(config.storage.log_db(), events::Log::open_read_only),
        log: log::Log::default(),
        disk: Database::new(config.storage.recorder_db(), Index::open_read_only),
        usage: storage::Known::default(),
        events: Database::new(config.storage.events_db(), Events::open_read_only),
        search: Database::new(config.storage.events_db(), Events::open_read_only),
        questions: Arc::new(Semaphore::new(2)),
        clips: Arc::new(Semaphore::new(1)),
        pace: clip::Pace::default(),
        shared_pace: clip::Pace::new(clip::SHARED_SPEED),
        exports: exports::Exports::new(config.storage.exports.clone()),
        notices: notices::Notices::default(),
        copies: Arc::default(),
        backup: backup::State::default(),
        summaries: summary::Summaries::default(),
        seen: seen::Seen::new(config.storage.seen_file()),
        challenges: passkey::Challenges::new()?,
        mode: mode::Kept::new(config.storage.mode_file()),
        home: home::Home::new(config.storage.home_file()),
        turners: turning::Turners::default(),
        listeners: own_events::Listeners::default(),
        system: system::System::default(),
        config: RwLock::new(Arc::new(config)),
    });
    let pages = ServeDir::new(web);
    let router = Router::new()
        .route("/api/session", get(session))
        .route("/api/login", post(log_in))
        .route(
            "/api/login/passkey",
            get(passkey::ask).post(passkey::log_in),
        )
        .route("/api/logout", post(log_out))
        .route("/api/cameras", get(cameras))
        .route(
            "/api/settings/cameras",
            get(settings::list)
                .post(settings::create)
                .layer(DefaultBodyLimit::max(settings::LONGEST_CAMERA)),
        )
        .route(
            "/api/settings/cameras/{camera}",
            axum::routing::patch(settings::edit)
                .delete(settings::remove)
                .layer(DefaultBodyLimit::max(settings::LONGEST_CAMERA)),
        )
        .route(
            "/api/settings",
            get(settings::general).patch(settings::edit_general),
        )
        .route("/api/passkeys", get(passkey::list).post(passkey::add))
        .route("/api/passkeys/new", post(passkey::offer))
        .route("/api/passkeys/{id}", axum::routing::delete(passkey::remove))
        .route(
            "/api/settings/users/{name}/passkeys",
            axum::routing::delete(passkey::remove_all),
        )
        .route(
            "/api/settings/users/{name}/code",
            get(settings::offer_code)
                .put(settings::set_code)
                .delete(settings::remove_code),
        )
        .route(
            "/api/settings/users/{name}",
            put(settings::set_user).delete(settings::remove_user),
        )
        .route("/api/settings/keys", get(keys::list).post(keys::create))
        .route(
            "/api/settings/keys/{name}",
            axum::routing::delete(keys::remove),
        )
        .route("/api/settings/messages", post(notices::create))
        .route(
            "/api/settings/messages/{name}",
            axum::routing::patch(notices::edit).delete(notices::remove),
        )
        .route("/api/settings/messages/{name}/try", post(notices::attempt))
        .route("/api/settings/messages/{name}/day", post(daily::attempt))
        .route("/api/settings/rehearse", post(notices::rehearse))
        .route("/api/settings/home", get(home::state).put(home::change))
        .route("/api/settings/home/phones", post(home::add))
        .route(
            "/api/settings/home/phones/{name}",
            axum::routing::delete(home::remove),
        )
        .route("/api/settings/order", put(settings::arrange))
        .route("/api/settings/mistakes", get(mistakes))
        .route("/api/settings/log", get(log::list))
        .route("/api/settings/update", get(update::show).post(update::ask))
        .route("/api/settings/groups", put(settings::group))
        .route("/api/settings/try", post(settings::attempt))
        .route("/api/settings/find", post(settings::find))
        .route("/api/settings/nearby", post(settings::nearby))
        .route(
            "/api/settings/frigate",
            post(settings::frigate).layer(DefaultBodyLimit::max(settings::LONGEST_FILE)),
        )
        .route("/api/storage", get(storage::storage))
        .route("/api/system", get(system::system))
        .route("/api/system/losses", get(system::losses))
        .route("/api/cameras/{camera}/areas", get(areas))
        .route("/api/cameras/{camera}/motion", get(found::motion))
        .route(
            "/api/cameras/{camera}/turn",
            get(turning::presets).post(turning::order),
        )
        .route("/api/cameras/{camera}/view", post(picture::accept))
        .route("/api/cameras/{camera}/recordings", get(recordings))
        .route("/api/cameras/{camera}/playlist.m3u8", get(hls))
        .route("/api/cameras/{camera}/clip.mp4", get(clip::clip))
        .route("/api/cameras/{camera}/glimpse.mp4", get(glimpse))
        .route("/api/cameras/{camera}/picture.jpg", get(picture::show))
        .route("/api/cameras/{camera}/segments/{file}", get(segment))
        .route("/api/cameras/{camera}/live", get(live_view))
        .route("/api/cameras/{camera}/live.mp4", get(live_file))
        .route("/api/events", get(found::list))
        .route("/api/events/marks", get(found::marks))
        .route(
            "/api/events/alike",
            post(found::compare_picture).layer(DefaultBodyLimit::max(question::LARGEST_PICTURE)),
        )
        .route("/api/activity", get(found::activity))
        .route("/api/summary", get(summary::summary))
        .route("/api/events/{id}", get(found::one))
        .route("/api/events/{id}/thumbnail.jpg", get(found::thumbnail))
        .route(
            "/api/events/{id}/face.jpg",
            get(people::face).delete(people::refuse_face),
        )
        .route("/api/events/{id}/plate.jpg", get(people::plate))
        .route("/api/people", get(people::list).post(people::add))
        .route(
            "/api/people/{id}",
            axum::routing::patch(people::rename).delete(people::remove),
        )
        .route("/api/people/{id}/face", post(people::add_from_event))
        .route(
            "/api/people/{id}/picture",
            post(people::add_picture).layer(DefaultBodyLimit::max(people::LONGEST_PICTURE)),
        )
        .route(
            "/api/faces/{id}",
            get(people::picture).delete(people::remove_picture),
        )
        .route(
            "/api/plates/{text}",
            put(people::name_plate).delete(people::forget_plate),
        )
        .route("/api/bookmarks", get(bookmarks::list).post(bookmarks::add))
        .route(
            "/api/bookmarks/{id}",
            axum::routing::delete(bookmarks::remove),
        )
        .route("/api/seen", put(seen::mark))
        .route("/api/mode", get(mode::show).put(mode::change))
        .route("/api/exports", get(exports::list).post(exports::create))
        .route(
            "/api/exports/{id}",
            axum::routing::patch(exports::rename).delete(exports::delete),
        )
        .route("/api/exports/{id}/video.mp4", get(exports::video))
        .route(
            "/api/exports/{id}/link",
            post(links::create).delete(links::remove),
        )
        .route("/api/shared/{token}", get(links::show))
        .route("/api/shared/{token}/video.mp4", get(links::video))
        .route("/api/shared/{token}/picture", get(links::picture))
        .route(
            "/api/exports/{id}/picture",
            get(exports::show_picture)
                .put(exports::take_picture)
                .layer(DefaultBodyLimit::max(exports::LONGEST_PICTURE)),
        )
        .route("/manifest.webmanifest", get(manifest))
        .route("/metrics", get(metrics::metrics))
        .route("/api/{*rest}", get(async || NOT_FOUND))
        .fallback_service(pages)
        .layer(DefaultBodyLimit::max(16 << 10))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app.clone());
    Ok((router, app))
}

/// Where a camera looks for something and where not, to draw it over the picture.
async fn areas(
    State(app): State<Shared>,
    Path(camera): Path<String>,
) -> Result<impl IntoResponse, Failure> {
    let cameras = app.cameras();
    let camera = cameras.iter().find(|c| c.name == camera);
    let detect = camera.and_then(|c| c.detect.as_ref()).ok_or(NOT_FOUND)?;
    Ok(Json(json!({
        "zones": detect.zones,
        "masks": detect.masks,
        "ignore": detect.ignore,
        "only_zones": detect.only_zones,
    })))
}

/// So old mistakes say nothing about how the camera looks now.
const MISTAKES_MS: i64 = 14 * 86_400_000;

/// Where something is taken for something else again and again. Below the settings,
/// because the answer is a change of them.
async fn mistakes(State(app): State<Shared>) -> Result<Json<Vec<events::Mistake>>, Failure> {
    let since = now_ms() - MISTAKES_MS;
    let mut found = app.events.query(move |db| db.mistakes(since)).await?;
    let config = app.config();
    found.retain_mut(|m| {
        let camera = config.cameras.iter().find(|c| c.name == m.camera);
        let Some(detect) = camera.and_then(|c| c.detect.as_ref()) else {
            return false;
        };
        m.objects.retain(|o| detect.objects.contains_key(o));
        let [from, _, to, _] = m.area.0.as_slice() else {
            return false;
        };
        // The settings may be newer than the events.
        let middle = [0, 1].map(|i| f32::midpoint(from[i], to[i]));
        let known = |o: &config::Object| detect.ignores(*o, middle[0], middle[1]);
        !m.objects.is_empty() && !m.objects.iter().all(known)
    });
    Ok(Json(found))
}

/// Serves until SIGTERM or SIGINT.
pub async fn run(config: Config, watch: Watch, place: Place, web: PathBuf) -> Result<()> {
    if !web.join("index.html").exists() {
        warn!("{} has no web pages, only the API works", web.display());
    }
    let address = config.api.listen;
    let (router, app) = router(config, place, &web)?;
    let history = app.config().storage.system_history();
    tokio::spawn(system::watch(app.clone()));
    tokio::spawn(settings::follow(app.clone(), watch));
    tokio::spawn(notices::run(app.clone()));
    tokio::spawn(notices::stay_alive(app.clone()));
    tokio::spawn(daily::run(app.clone()));
    tokio::spawn(bookmarks::stay_whole(app.clone()));
    tokio::spawn(home::run(app.clone()));
    tokio::spawn(own_events::run(app.clone()));
    let copied = app.clone();
    // Not one of the threads that are waited for at the end: the other place may be slow.
    std::thread::Builder::new()
        .name("copies".into())
        .spawn(move || copies::run(|| copied.config(), &copied.copies, now_ms))?;
    let kept = app.clone();
    std::thread::Builder::new()
        .name("backup".into())
        .spawn(move || backup::run(&kept))?;
    let noted = app.clone();
    std::thread::Builder::new()
        .name("log".into())
        .spawn(move || log::run(&noted))?;
    let router = router.into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;
    info!("listening on http://{address}");
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    // Viewers hold connections open for hours, so do not wait for them.
    let result = tokio::select! {
        result = axum::serve(listener, router) => result.map_err(Into::into),
        _ = terminate.recv() => Ok(()),
        _ = tokio::signal::ctrl_c() => Ok(()),
    };
    app.system.save(&history);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_200_000_000_000;

    struct Fixture {
        dir: tempfile::TempDir,
        router: Router,
        app: Shared,
    }

    struct Answer {
        status: StatusCode,
        headers: HeaderMap,
        body: String,
    }

    impl Fixture {
        fn new(extra: &str) -> Self {
            Self::build("", extra)
        }
        fn build(storage: &str, extra: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().display();
            let storage = storage.replace("{root}", &root.to_string());
            std::fs::create_dir(dir.path().join("exports")).unwrap();
            let text = format!(
                "[storage]\nrecordings='{root}/rec'\ndata='{root}'\n{storage}\n{extra}\n\
                 [[camera]]\nname='cam'\ntitle='Gate'\nmain='rtsp://user:hunter2@10.9.8.7/x'"
            );
            let file = dir.path().join("nvr.toml");
            std::fs::write(&file, text).unwrap();
            let config = Config::load(&file).unwrap();
            let place = Place {
                config: file,
                go2rtc: Some(dir.path().join("go2rtc.json")),
                update: Some(dir.path().join("update")),
            };
            let web = dir.path().join("web");
            std::fs::create_dir_all(&web).unwrap();
            std::fs::write(web.join("index.html"), "<html>").unwrap();
            std::fs::write(dir.path().join("secret.txt"), "hunter2").unwrap();
            let s = Segment {
                camera: "cam".into(),
                start_ms: T0,
                duration_ms: 10_000,
                media_duration: 900_000,
                bytes: 1000,
                init_len: 100,
                key: true,
                done: true,
                ..Segment::default()
            };
            let mut index = Index::open(&config.storage.recorder_db()).unwrap();
            index.save([&s]).unwrap();
            let file = s.path(&config.storage.recordings);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, vec![b'v'; 1000]).unwrap();
            let (router, app) = router(config, place, &web).unwrap();
            Self { router, app, dir }
        }

        async fn send(
            &self,
            method: &str,
            uri: &str,
            headers: &[(&str, &str)],
            body: impl AsRef<[u8]>,
        ) -> Answer {
            let mut request = Request::builder().method(method).uri(uri);
            if !headers.iter().any(|h| h.0 == "host") {
                request = request.header("host", "localhost:8080");
            }
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let request = request.body(Body::from(body.as_ref().to_vec())).unwrap();
            let response = self.router.clone().oneshot(request).await.unwrap();
            let (parts, body) = response.into_parts();
            let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
            Answer {
                status: parts.status,
                headers: parts.headers,
                body: String::from_utf8_lossy(&bytes).into_owned(),
            }
        }
        async fn get(&self, uri: &str) -> Answer {
            self.send("GET", uri, &[], "").await
        }
    }

    fn with_user() -> String {
        let hash = hash_password("pw").unwrap();
        format!("[[api.user]]\nname='eva'\npassword_hash='{hash}'")
    }

    #[tokio::test]
    async fn a_sign_of_life_is_sent_only_while_something_is_recorded() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let f = Fixture::new(&format!("[alive]\nurl='http://127.0.0.1:{port}/hunter2'"));
        let alive = f.app.config().alive.clone().unwrap();
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        let mut save = |heartbeat_ms, error: Option<&str>, state| {
            let recorder = index::RecorderStatus {
                heartbeat_ms,
                error: error.map(str::to_owned),
                ..Default::default()
            };
            let camera = index::CameraStatus {
                state,
                ..Default::default()
            };
            index.save_status(&recorder, &[("cam".to_owned(), camera)])
        };
        let reason = async || {
            notices::tell_alive(&f.app, alive.clone()).await;
            f.app.notices.state()["alive"].clone()
        };
        use index::State::{Recording, Waiting};
        assert!(
            reason().await["error"]
                .as_str()
                .unwrap()
                .contains("does not run")
        );
        save(now_ms(), Some("the disk is full"), Recording).unwrap();
        assert!(
            reason().await["error"]
                .as_str()
                .unwrap()
                .contains("problem")
        );
        save(now_ms(), None, Waiting).unwrap();
        assert!(
            reason().await["error"]
                .as_str()
                .unwrap()
                .contains("no camera")
        );
        assert!(
            listener.accept().is_err(),
            "nobody was told that all is well"
        );

        listener.set_nonblocking(false).unwrap();
        let asked = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1000];
            let length = stream.read(&mut request).unwrap();
            let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
            stream.write_all(answer).unwrap();
            String::from_utf8_lossy(&request[..length]).into_owned()
        });
        save(now_ms(), None, Recording).unwrap();
        let state = reason().await;
        assert_eq!(state["error"], serde_json::Value::Null, "{state}");
        assert!(state["time_ms"].is_i64());
        assert!(asked.join().unwrap().starts_with("GET /hunter2"));
    }

    #[tokio::test]
    async fn a_detection_that_stopped_is_known_where_messages_are_made() {
        let f = Fixture::new("");
        let config = f.app.config();
        assert!(notices::detection(&f.app, &config).await.is_none());
        let mut events = Events::open(&config.storage.events_db()).unwrap();
        let analyzer = events::AnalyzerStatus {
            heartbeat_ms: T0,
            error: Some("the card is gone".into()),
            ..Default::default()
        };
        events.save_status(&analyzer, &[]).unwrap();
        let (known, _) = notices::detection(&f.app, &config).await.unwrap();
        assert_eq!(known, analyzer);
        let without = Fixture::new("[detect]\nenabled=false");
        Events::open(&without.app.config().storage.events_db()).unwrap();
        let config = without.app.config();
        assert!(notices::detection(&without.app, &config).await.is_none());
    }

    #[tokio::test]
    async fn the_computer_is_measured_only_for_those_who_may() {
        let f = Fixture::new("");
        let empty = f.get("/api/system?minutes=60").await;
        let found: serde_json::Value = serde_json::from_str(&empty.body).unwrap();
        assert_eq!(found["series"]["cpu"].as_array().unwrap().len(), 240);
        assert_eq!(found["step_ms"], 15_000);
        assert_eq!(found["cameras"][0]["title"], "Gate");
        assert!(found["now"]["cpu"].is_null() && found["card"].is_null());
        assert!(!empty.body.contains("hunter2") && !empty.body.contains("10.9.8.7"));
        for odd in ["", "?minutes=x"] {
            let odd = f.get(&format!("/api/system{odd}")).await;
            assert_eq!(odd.status, StatusCode::BAD_REQUEST);
        }
        for minutes in ["-9223372036854775808", "0", "9223372036854775807"] {
            let much = f.get(&format!("/api/system?minutes={minutes}")).await;
            assert_eq!(much.status, StatusCode::OK, "{minutes}");
            assert!(much.body.len() < 100_000);
        }
        let closed = Fixture::new(&with_user());
        let answer = closed.get("/api/system?minutes=60").await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn losses_are_told_by_the_half_hour() {
        let f = Fixture::new("");
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        let at = |ago_min: i64, lost_packets| Segment {
            camera: "cam".into(),
            start_ms: now_ms() - ago_min * 60_000,
            lost_packets,
            ..Segment::default()
        };
        index
            .save([&at(0, 5), &at(180, 7), &at(300, 0), &at(3000, 9)])
            .unwrap();
        let answer = f.get("/api/system/losses").await;
        assert_eq!(answer.status, StatusCode::OK);
        let found: serde_json::Value = serde_json::from_str(&answer.body).unwrap();
        assert_eq!(found["step_ms"], 1_800_000);
        assert_eq!(found["from_ms"].as_i64().unwrap() % 1_800_000, 0);
        let camera = &found["cameras"][0];
        assert_eq!(
            (&camera["name"], &camera["title"]),
            (&json!("cam"), &json!("Gate"))
        );
        let lost: Vec<_> = camera["lost"].as_array().unwrap().iter().collect();
        assert_eq!(lost.len(), 48);
        // The last one is the half hour that is not over.
        assert_eq!((lost[47], lost[41]), (&json!(5), &json!(7)));
        assert_eq!(lost.iter().filter(|n| ***n == json!(0)).count(), 46);
    }

    #[tokio::test]
    async fn recordings_can_be_found_and_fetched() {
        let f = Fixture::new("");
        let base = "/api/cameras/cam";
        let (from, to) = (T0 - 1000, T0 + 60_000);
        let found = f
            .get(&format!("{base}/recordings?from={from}&to={to}"))
            .await;
        assert_eq!(
            found.body,
            format!("{{\"ranges\":[[{T0},{}]],\"damaged\":[]}}", T0 + 10_000)
        );
        let list = f
            .get(&format!("{base}/playlist.m3u8?from={from}&to={to}"))
            .await;
        assert!(
            list.body.contains(&format!("\nsegments/{T0}.mp4\n")),
            "{}",
            list.body
        );
        let part = f
            .send(
                "GET",
                &format!("{base}/segments/{T0}.mp4"),
                &[("range", "bytes=100-999")],
                "",
            )
            .await;
        assert_eq!(
            (part.status, part.body.len()),
            (StatusCode::PARTIAL_CONTENT, 900)
        );
        assert_eq!(part.headers["content-type"], "video/mp4");
        let empty = f.get(&format!("{base}/playlist.m3u8?from=0&to=1000")).await;
        assert_eq!(empty.status, StatusCode::NOT_FOUND);
    }

    /// A real file with ten frames, one per second, of 200 kB each: aaa, bbb, ...
    fn record_ten_seconds(f: &Fixture) {
        let info = media::mp4::StreamInfo {
            entry: b"\0\0\0\x08avc1".to_vec(),
            codec: "avc1.640033".into(),
            width: 640,
            height: 480,
            sound: None,
        };
        let frame = |i: u8| media::mp4::Sample {
            duration: 90_000,
            offset: 0,
            key: i == 0,
            data: vec![b'a' + i; 200_000],
        };
        let samples: Vec<_> = (0..10).map(frame).collect();
        let head = media::mp4::header(&info);
        let file = [head.clone(), media::mp4::fragment(1, 0, &samples)].concat();
        let segment = Segment {
            camera: "cam".into(),
            start_ms: T0,
            duration_ms: 10_000,
            media_duration: 900_000,
            bytes: file.len() as i64,
            init_len: head.len() as i64,
            key: true,
            done: true,
            ..Segment::default()
        };
        let config = f.dir.path();
        std::fs::write(segment.path(&config.join("rec")), &file).unwrap();
        let mut index = Index::open(&config.join("recorder.db")).unwrap();
        index.save([&segment]).unwrap();
    }

    #[tokio::test]
    async fn a_part_of_a_recording_becomes_one_file() {
        let f = Fixture::new("");
        record_ten_seconds(&f);

        let base = "/api/cameras/cam/clip.mp4";
        let uri = format!("{base}?from={}&to={}", T0 + 2000, T0 + 3500);
        let answer = f.get(&uri).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.headers["content-type"], "video/mp4");
        assert_eq!(answer.headers["content-disposition"], "attachment");
        for letter in ['a', 'b', 'c', 'd'] {
            let count = answer.body.matches(letter).count();
            assert!((200_000..200_100).contains(&count), "{letter}: {count}");
        }
        assert!(answer.body.ends_with("ddd"), "nothing after the end");
        let empty = f.get(&format!("{base}?from=5&to=6")).await;
        assert_eq!(empty.status, StatusCode::NOT_FOUND);
        let long = f.get(&format!("{base}?from=0&to=3600001")).await;
        assert_eq!(long.status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_moment_of_a_recording_is_one_picture() {
        let f = Fixture::new("");
        record_ten_seconds(&f);
        let base = "/api/cameras/cam/glimpse.mp4";
        let answer = f.get(&format!("{base}?at={}", T0 + 7000)).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.headers["content-type"], "video/mp4");
        let covers = format!("{T0}-{}", T0 + 10_000);
        assert_eq!(answer.headers["x-covers"], covers.as_str());
        assert!(answer.body.ends_with("aaa"));
        assert!(!answer.body.contains("bbb"));
        for (at, status) in [(5, 404), (T0 + 10_000, 404), (-1, 400), (i64::MAX, 400)] {
            let answer = f.get(&format!("{base}?at={at}")).await;
            assert_eq!(answer.status, status, "{at}");
        }
    }

    async fn exports(f: &Fixture) -> Vec<serde_json::Value> {
        let a = f.get("/api/exports").await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.body);
        let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
        value["exports"].as_array().unwrap().clone()
    }

    fn with_exports() -> Fixture {
        let f = Fixture::build("exports='{root}/exports'", "");
        record_ten_seconds(&f);
        f
    }

    #[tokio::test]
    async fn a_part_of_a_recording_is_kept_on_the_server() {
        let f = with_exports();
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        let mut s = index.get("cam", T0).unwrap().unwrap();
        (s.lost_packets, s.damage) = (4, Some((3000, 9000)));
        index.save([&s]).unwrap();
        let json = [("content-type", "application/json")];
        let body =
            json!({ "camera": "cam", "from": T0 + 2000, "to": T0 + 3500, "name": " Parcel " });
        let made = f
            .send("POST", "/api/exports", &json, &body.to_string())
            .await;
        assert_eq!(made.status, StatusCode::ACCEPTED, "{}", made.body);
        let made: serde_json::Value = serde_json::from_str(&made.body).unwrap();
        let id = made["id"].as_str().unwrap().to_owned();
        let mut list = exports(&f).await;
        for _ in 0..200 {
            if list.iter().all(|e| e["done"] == 1.0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            list = exports(&f).await;
        }
        assert_eq!(list.len(), 1);
        let (one, uri) = (&list[0], format!("/api/exports/{id}"));
        assert_eq!(
            (&one["name"], &one["title"]),
            (&json!("Parcel"), &json!("Gate"))
        );
        assert_eq!(
            (&one["done"], &one["error"], &one["picture"]),
            (&json!(1.0), &json!(null), &json!(false))
        );
        // It begins at a keyframe before the wanted moment, and says so.
        assert_eq!(one["start_ms"], T0);
        // Only what is damaged within it counts.
        let end = one["end_ms"].as_i64().unwrap();
        assert!((T0 + 3001..T0 + 9000).contains(&end));
        assert_eq!(one["damaged_ms"], end - T0 - 3000);

        // The same file as a download, and players can jump in it.
        let clip = format!(
            "/api/cameras/cam/clip.mp4?from={}&to={}",
            T0 + 2000,
            T0 + 3500
        );
        let video = f.get(&format!("{uri}/video.mp4")).await;
        assert!(video.body == f.get(&clip).await.body);
        assert_eq!(
            one["bytes"],
            video.headers["content-length"]
                .to_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        );
        let range = [("range", "bytes=8-107")];
        let part = f.send("GET", &format!("{uri}/video.mp4"), &range, "").await;
        assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.headers["content-length"], "100");

        // Recordings are deleted some day, this is not.
        std::fs::remove_dir_all(f.dir.path().join("rec/cam")).unwrap();
        assert_eq!(
            f.get(&format!("{uri}/video.mp4")).await.status,
            StatusCode::OK
        );

        let named = f
            .send("PATCH", &uri, &json, r#"{"name":"Two parcels"}"#)
            .await;
        assert_eq!(named.status, StatusCode::NO_CONTENT);
        assert_eq!(exports(&f).await[0]["name"], "Two parcels");
        f.send("PATCH", &uri, &json, r#"{"name":"  "}"#).await;
        assert_eq!(exports(&f).await[0]["name"], json!(null));

        assert_eq!(
            f.send("DELETE", &uri, &[], "").await.status,
            StatusCode::NO_CONTENT
        );
        assert!(exports(&f).await.is_empty());
        assert_eq!(
            f.get(&format!("{uri}/video.mp4")).await.status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn what_disappears_meanwhile_does_not_cost_the_whole_export() {
        let f = with_exports();
        let root = f.dir.path().join("rec");
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        let first = index.get("cam", T0).unwrap().unwrap();
        let second = Segment {
            start_ms: T0 + 10_000,
            ..first.clone()
        };
        std::fs::copy(first.path(&root), second.path(&root)).unwrap();
        index.save([&second]).unwrap();
        // Nothing is copied before this is over.
        let later = tokio::time::Instant::now() + Duration::from_secs(2);
        f.app.pace.hold(later).await;

        let json = [("content-type", "application/json")];
        let body = json!({ "camera": "cam", "from": T0, "to": T0 + 20_000 });
        let made = f
            .send("POST", "/api/exports", &json, &body.to_string())
            .await;
        assert_eq!(made.status, StatusCode::ACCEPTED, "{}", made.body);
        while exports(&f).await[0]["bytes"] == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let id = exports(&f).await[0]["id"].as_str().unwrap().to_owned();
        let file = |end: &str| f.dir.path().join("exports").join(format!("{id}.{end}"));
        let first_attempt = loop {
            if let Ok(file) = std::fs::File::open(file("mp4.part")) {
                break file;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        // It is known what the file will hold, but this part is gone.
        std::fs::remove_file(second.path(&root)).unwrap();
        let mut list = exports(&f).await;
        assert_ne!(list[0]["done"], 1.0, "too late for this test");
        while list[0]["done"] != 1.0 && list[0]["error"].is_null() {
            tokio::time::sleep(Duration::from_millis(5)).await;
            list = exports(&f).await;
        }
        assert_eq!(list[0]["error"], json!(null));
        assert_eq!(
            (&list[0]["end_ms"], &list[0]["missing_ms"]),
            (&json!(T0 + 10_000), &json!(10_000))
        );
        // What the first attempt had written did not take the place of the second one.
        let number = |m: std::fs::Metadata| std::os::unix::fs::MetadataExt::ino(&m);
        assert_ne!(
            number(first_attempt.metadata().unwrap()),
            number(std::fs::metadata(file("mp4")).unwrap())
        );
    }

    #[tokio::test]
    async fn an_export_takes_turns_with_clips() {
        let f = with_exports();
        // Somebody else reads from the disk.
        let turn = f.app.clips.clone().acquire_owned().await.unwrap();
        let json = [("content-type", "application/json")];
        let body = json!({ "camera": "cam", "from": T0, "to": T0 + 10_000 }).to_string();
        let made = f.send("POST", "/api/exports", &json, &body).await;
        assert_eq!(made.status, StatusCode::ACCEPTED, "{}", made.body);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(exports(&f).await[0]["bytes"], 0, "it has to wait");
        drop(turn);
        for _ in 0..500 {
            if exports(&f).await[0]["done"] == 1.0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it never went on");
    }

    #[tokio::test]
    async fn exports_accept_no_nonsense() {
        let f = with_exports();
        let json = [("content-type", "application/json")];
        let ask = async |camera: &str, from: i64, to: i64, name: &str| {
            let body = json!({ "camera": camera, "from": from, "to": to, "name": name });
            f.send("POST", "/api/exports", &json, &body.to_string())
                .await
                .status
                .as_u16()
        };
        assert_eq!(ask("../x", T0, T0 + 1000, "").await, 404);
        assert_eq!(ask("cam", T0, T0, "").await, 400);
        assert_eq!(ask("cam", T0, T0 + DAY_MS + 1, "").await, 400);
        assert_eq!(ask("cam", 5, 6, "").await, 404);
        let fast = json!({ "camera": "cam", "from": T0, "to": T0 + 1000, "speed": 1 });
        let fast = f
            .send("POST", "/api/exports", &json, &fast.to_string())
            .await;
        assert_eq!(fast.status, StatusCode::BAD_REQUEST);
        assert_eq!(ask("cam", T0, T0 + 1000, &"x".repeat(101)).await, 400);
        for uri in ["..%2F..%2Fsecret", "a.b", "missing"] {
            let uri = format!("/api/exports/{uri}");
            let status = f.send("PATCH", &uri, &json, r#"{"name":"x"}"#).await.status;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            let video = f.get(&format!("{uri}/video.mp4")).await;
            assert_eq!(video.status, StatusCode::NOT_FOUND, "{uri}");
            assert!(!video.body.contains("hunter2"));
        }
        let page = f
            .send("PUT", "/api/exports/missing/picture", &[], "<html>")
            .await;
        assert_eq!(page.status, StatusCode::BAD_REQUEST);
        assert!(exports(&f).await.is_empty());

        // Without a directory there is nothing of it.
        let f = Fixture::new("");
        assert_eq!(f.get("/api/exports").await.status, StatusCode::NOT_FOUND);
        assert!(
            f.get("/api/cameras")
                .await
                .body
                .contains("\"exports\":false")
        );
        let f = Fixture::new(&with_user());
        for uri in [
            "/api/exports",
            "/api/exports/a/video.mp4",
            "/api/exports/a/picture",
        ] {
            assert_eq!(f.get(uri).await.status, StatusCode::UNAUTHORIZED, "{uri}");
        }
    }

    #[tokio::test]
    async fn nonsense_is_refused() {
        let f = Fixture::new("");
        for (uri, status) in [
            ("/api/cameras/cam/recordings?from=5&to=5", 400),
            ("/api/cameras/cam/recordings?from=0&to=99999999999", 400),
            (
                "/api/cameras/cam/recordings?from=-9223372036854775808&to=9223372036854775807",
                400,
            ),
            ("/api/cameras/cam/recordings?from=x&to=1", 400),
            ("/api/cameras/..%2F../recordings?from=0&to=1", 404),
            ("/api/cameras/cam/segments/..%2F..%2Fsecret.txt", 404),
            ("/api/cameras/cam/segments/5.mp4", 404),
            ("/api/nope", 404),
            ("/..%2Fsecret.txt", 404),
            ("/../secret.txt", 404),
        ] {
            let a = f.get(uri).await;
            assert_eq!(a.status.as_u16(), status, "{uri}: {}", a.body);
            assert!(!a.body.contains("hunter2"));
        }
    }

    #[tokio::test]
    async fn status_shows_no_address_or_password() {
        let f = Fixture::new("");
        let a = f.get("/api/cameras").await;
        assert!(a.body.contains("\"title\":\"Gate\"") && a.body.contains("\"running\":false"));
        for secret in ["hunter2", "10.9.8.7", "user"] {
            assert!(!a.body.contains(secret), "{}", a.body);
        }
    }

    /// Stands for go2rtc: takes one viewer for each answer, sends the messages, and tells
    /// what it was asked.
    async fn go2rtc(answers: Vec<Vec<&'static str>>) -> (u16, tokio::sync::mpsc::Receiver<String>) {
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (told, asked) = tokio::sync::mpsc::channel(9);
        tokio::spawn(async move {
            for answer in answers {
                let (socket, _) = listener.accept().await.unwrap();
                let mut viewer = tokio_tungstenite::accept_async(socket).await.unwrap();
                let first = viewer.next().await.unwrap().unwrap();
                told.send(first.to_string()).await.unwrap();
                for text in answer {
                    let message = match text.starts_with('{') {
                        true => Message::Text(text.into()),
                        false => Message::Binary(text.into()),
                    };
                    viewer.send(message).await.unwrap();
                }
                // Until the viewer leaves, or at once if it waits for more.
                let _ = viewer.close(None).await;
            }
        });
        (port, asked)
    }

    #[tokio::test]
    async fn programs_get_live_video_as_a_file() {
        let kind = r#"{"type":"mse","value":"video/mp4; codecs=\"avc1.640033\""}"#;
        let error = r#"{"type":"error","value":"dial rtsp://user:hunter2@10.9.8.7"}"#;
        let (port, mut asked) = go2rtc(vec![
            vec![kind, "begin", "picture", "picture"],
            vec![error],
            vec![kind],
        ])
        .await;
        let f = Fixture::new(&format!("[api]\ngo2rtc='http://127.0.0.1:{port}'"));
        let uri = "/api/cameras/cam/live.mp4";
        let video = f.get(uri).await;
        assert_eq!(video.status, StatusCode::OK);
        assert_eq!(video.headers["content-type"], "video/mp4");
        assert_eq!(video.headers["cache-control"], "no-store");
        assert_eq!(video.body, "beginpicturepicture");
        let question = asked.recv().await.unwrap();
        assert!(question.contains("avc1") && question.contains("hvc1"));
        // The owner has not allowed sound.
        assert!(!question.contains("mp4a"), "{question}");

        // An error, instead of a file without anything in it.
        for _ in 0..2 {
            let nothing = f.get(uri).await;
            assert_eq!(nothing.status, StatusCode::SERVICE_UNAVAILABLE);
            assert!(!nothing.body.contains("hunter2"), "{}", nothing.body);
        }
        // Nobody listens there any more.
        let nothing = f.get(uri).await;
        assert_eq!(nothing.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(f.get("/api/cameras/none/live.mp4").await.status, 404);
        assert_eq!(f.app.live.available_permits(), MAX_LIVE);
        // A program that never closes its videos leaves room for people.
        let taken = u32::try_from(MAX_LIVE - FOR_PEOPLE).unwrap();
        let _taken = f.app.live.clone().acquire_many_owned(taken).await.unwrap();
        assert!(f.get(uri).await.body.contains("too many programs"));
        assert!(seat(&f.app, "cam", false).await.is_ok());
    }

    #[tokio::test]
    async fn a_camera_that_refuses_the_login_is_not_asked_by_every_visitor() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 8192]);
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let no = b"HTTP/1.1 401 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                stream.write_all(no).unwrap();
            }
        });
        let f = Fixture::new(&format!(
            "[[camera]]\nname='turns'\nmain='rtsp://eva:hunter2@127.0.0.1/x'\nptz_port={port}"
        ));
        for _ in 0..5 {
            let answer = f.get("/api/cameras/turns/turn").await;
            assert_eq!(answer.status, StatusCode::BAD_GATEWAY);
            assert!(answer.body.contains("refused the login"), "{}", answer.body);
        }
        // The time and one question.
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_bell_that_hangs_up_at_once_has_rung() {
        let f = Fixture::new("");
        let busy = f.app.changing.lock().await;
        let bell = events::Bookmark {
            id: 0,
            camera: "cam".into(),
            start_ms: T0,
            end_ms: T0,
            text: "Bell".into(),
            source: None,
        };
        let ring = bookmarks::mark(&f.app, bell, 0, true);
        let gone = tokio::time::timeout(Duration::from_millis(50), ring).await;
        assert!(gone.is_err(), "it had to wait and was given up");
        drop(busy);
        for _ in 0..100 {
            if !f.app.notices.new_marks().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("nobody was told");
    }

    #[tokio::test]
    async fn status_says_how_far_recordings_reach() {
        let f = Fixture::new("");
        let body = f.get("/api/cameras").await.body;
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        let camera = &value["cameras"][0];
        assert_eq!(camera["oldest_ms"], T0);
        assert_eq!(camera["newest_ms"], T0 + 10_000);
        assert_eq!(camera["state"], "connecting");
        assert_eq!(value["recorder"]["seen_ms"], 0);
        // Here nobody has told the commit.
        assert!(value["version"].is_null() && value.get("version").is_some());
    }

    #[tokio::test]
    async fn everything_but_the_page_needs_a_login() {
        let f = Fixture::new(&with_user());
        for path in [
            "/api/cameras".to_owned(),
            "/api/cameras/cam/live".to_owned(),
            "/api/cameras/cam/live.mp4".to_owned(),
            format!("/api/cameras/cam/glimpse.mp4?at={T0}"),
            format!("/api/cameras/cam/segments/{T0}.mp4"),
            "/api/cameras/cam/playlist.m3u8?from=0&to=1".to_owned(),
            "/api/cameras/cam/clip.mp4?from=0&to=1".to_owned(),
            "/api/nope".to_owned(),
        ] {
            assert_eq!(
                f.get(&path).await.status,
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
        assert_eq!(f.get("/").await.status, StatusCode::OK);
        let session = f.get("/api/session").await.body;
        assert!(session.contains("\"login_required\":true") && session.contains("\"user\":null"));

        let json = [("content-type", "application/json")];
        let wrong = r#"{"name":"eva","password":"no"}"#;
        let refused = f.send("POST", "/api/login", &json, wrong).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
        assert!(!refused.headers.contains_key("set-cookie"));
        let right = r#"{"name":"eva","password":"pw"}"#;
        let opened = f.send("POST", "/api/login", &json, right).await;
        assert_eq!(opened.status, StatusCode::NO_CONTENT);
        let cookie = opened.headers["set-cookie"].to_str().unwrap();
        let cookie = [("cookie", cookie.split(';').next().unwrap())];
        assert_eq!(
            f.send("GET", "/api/cameras", &cookie, "").await.status,
            StatusCode::OK
        );
        f.send("POST", "/api/logout", &cookie, "").await;
        let after = f.send("GET", "/api/cameras", &cookie, "").await;
        assert_eq!(after.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn the_page_can_be_added_to_a_home_screen_before_the_login() {
        let f = Fixture::new(&with_user());
        let answer = f.get("/manifest.webmanifest").await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.headers["content-type"], "application/manifest+json");
        let value: serde_json::Value = serde_json::from_str(&answer.body).unwrap();
        assert_eq!(value["name"], config::TITLE);
    }

    #[tokio::test]
    async fn foreign_pages_cannot_use_the_server() {
        let f = Fixture::new("");
        for headers in [
            [("host", "evil.example")],
            [("origin", "http://evil.example")],
        ] {
            let a = f.send("GET", "/api/cameras", &headers, "").await;
            assert_eq!(a.status, StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn it_is_told_how_many_cameras_are_recorded() {
        let f = Fixture::new("");
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        let mut told = async |state, heartbeat_ms, error: Option<&str>| {
            let recorder = index::RecorderStatus {
                heartbeat_ms,
                ..Default::default()
            };
            let camera = index::CameraStatus {
                state,
                error: error.map(str::to_owned),
                ..Default::default()
            };
            // One that was removed from the settings does not count.
            let cameras = [("cam".to_owned(), camera.clone()), ("gone".into(), camera)];
            index.save_status(&recorder, &cameras).unwrap();
            let body = f.get("/api/cameras").await.body;
            let body: serde_json::Value = serde_json::from_str(&body).unwrap();
            body["recorded"].clone()
        };
        use index::State::{Recording, Waiting};
        assert_eq!(told(Recording, now_ms(), None).await, 1);
        let full = Some("cannot write the recording: the disk is full");
        assert_eq!(told(Recording, now_ms(), full).await, 0);
        assert_eq!(told(Waiting, now_ms(), None).await, 0);
        // What a recorder said that has died is not true any more.
        let long_ago = now_ms() - 2 * HEARTBEAT_MS;
        assert_eq!(told(Recording, long_ago, None).await, 0);
    }

    #[tokio::test]
    async fn page_works_before_the_recorder_ever_ran() {
        let f = Fixture::new("");
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(f.dir.path().join(format!("recorder.db{suffix}")));
        }
        assert_eq!(f.get("/api/cameras").await.status, StatusCode::OK);
        let found = f.get("/api/cameras/cam/recordings?from=0&to=1").await;
        assert_eq!(found.status, StatusCode::SERVICE_UNAVAILABLE);
    }

    fn add_events(f: &Fixture) {
        use config::Object;
        use events::{Area, Change, Event, Point};
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let area = Area {
            x: 0.1,
            y: 0.2,
            w: 0.3,
            h: 0.4,
        };
        for (id, object) in [(1, Object::Person), (2, Object::Dog), (3, Object::Person)] {
            let start_ms = T0 + id * 1000;
            let e = Event {
                id,
                camera: "cam".into(),
                object,
                start_ms,
                last_ms: start_ms + 500,
                end_ms: (id != 3).then_some(start_ms + 500),
                score: 0.75,
                best_ms: start_ms,
                area,
                zones: vec!["yard".into()],
                speed: None,
                description: None,
                recognised: events::Recognised::default(),
            };
            let point = Point {
                time_ms: start_ms,
                area,
                score: 0.75,
            };
            db.apply(&[
                Change::Event(e),
                Change::Point(id, point),
                Change::Thumbnail(id, b"jpeg".to_vec()),
            ])
            .unwrap();
        }
    }

    #[tokio::test]
    async fn events_can_be_filtered_and_paged() {
        let f = Fixture::new("");
        add_events(&f);
        let ids = async |query: &str| {
            let a = f.get(&format!("/api/events?{query}")).await;
            assert_eq!(a.status, StatusCode::OK, "{query}: {}", a.body);
            let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
            let list = value["events"].as_array().unwrap();
            let ids: Vec<_> = list.iter().map(|e| e["id"].as_i64().unwrap()).collect();
            (ids, value["next"].as_str().map(ToOwned::to_owned))
        };
        assert_eq!(ids("").await, (vec![3, 2, 1], None));
        assert_eq!(ids("object=dog,cat&camera=cam").await.0, [2]);
        assert_eq!(ids("camera=other").await.0, [0; 0]);
        assert_eq!(ids("zone=yard&min_score=0.8").await.0, [0; 0]);
        assert_eq!(ids(&format!("to={}", T0 + 2000)).await.0, [1]);
        let (first, next) = ids("limit=2").await;
        assert_eq!(first, [3, 2]);
        let next = next.unwrap();
        assert_eq!(
            ids(&format!("limit=2&before={next}")).await,
            (vec![1], None)
        );

        // Going through the events one after another, in both directions.
        let (newer, next) = ids(&format!("limit=1&after={}-1", T0 + 1000)).await;
        assert_eq!((newer, next), (vec![2], Some(format!("{}-2", T0 + 2000))));
        assert_eq!(ids(&format!("after={}-3", T0 + 3000)).await.0, [0; 0]);

        let any = format!("periods=0-{},{}-{}", T0 + 1000, T0 + 2600, T0 + 9000);
        assert_eq!(ids(&any).await.0, [3]);
        let around = format!("periods={}-{}", T0 + 1400, T0 + 2001);
        assert_eq!(ids(&around).await.0, [2, 1]);
        assert_eq!(ids("zones=%5B%22a,b%22,%22yard%22%5D").await.0, [3, 2, 1]);
        assert_eq!(ids("zones=%5B%22a,b%22%5D").await.0, [0; 0]);
        assert_eq!(ids("zone=yard&came_from=").await.0, [3, 2, 1]);
        assert_eq!(ids("zone=yard&came_from=street").await.0, [0; 0]);
        assert_eq!(ids("min_ms=500").await.0, [3, 2, 1]);
        assert_eq!(ids("min_kmh=5").await.0, [0; 0]);
        assert_eq!(ids("min_ms=501").await.0, [0; 0]);

        let many = format!("periods={}", vec!["1-2"; 63].join(","));
        for query in [
            "object=ghost",
            "before=5",
            "camera=..%2Fx",
            "from=soon",
            "before=1-1&after=1-1",
            "periods=5-5",
            "zones=yard",
            &many,
        ] {
            let a = f.get(&format!("/api/events?{query}")).await;
            assert_eq!(a.status, StatusCode::BAD_REQUEST, "{query}");
        }
    }

    #[tokio::test]
    async fn motion_is_searched_in_a_part_of_the_picture() {
        let f = Fixture::new("");
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let mut places = events::Places::default();
        places.add(&events::Area {
            x: 0.0,
            y: 0.0,
            w: 0.2,
            h: 0.2,
        });
        let moved = events::Movement {
            camera: "cam".into(),
            time_ms: T0,
            places,
        };
        db.apply(&[events::Change::Movement(moved)]).unwrap();
        let ask = async |part: &str| {
            let to = T0 + 60_000;
            f.get(&format!("/api/cameras/cam/motion?from={T0}&to={to}&{part}"))
                .await
        };
        let there = ask("x=0.1&y=0.1&w=0.3&h=0.3").await;
        let expected = json!({ "ranges": [[T0, T0 + 10_000]], "since_ms": T0 });
        assert_eq!(there.body, expected.to_string());
        let elsewhere = ask("x=0.5&y=0.1&w=0.3&h=0.3").await;
        assert!(elsewhere.body.contains("\"ranges\":[]"));
        for bad in ["x=0.5&y=0.1&w=0.3", "x=-1&y=0&w=1&h=1", "x=NaN&y=0&w=1&h=1"] {
            assert_eq!(ask(bad).await.status, StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[tokio::test]
    async fn many_events_at_a_glance() {
        let f = Fixture::new("");
        add_events(&f);
        let get = async |uri: &str| {
            let a = f.get(uri).await;
            assert_eq!(a.status, StatusCode::OK, "{uri}: {}", a.body);
            serde_json::from_str::<serde_json::Value>(&a.body).unwrap()
        };
        let time = format!("from={}&to={}", T0, T0 + 10_000);
        let marks = get(&format!("/api/events/marks?camera=cam&{time}")).await;
        let marks = marks["marks"].as_array().unwrap();
        assert_eq!((marks.len(), &marks[1]["objects"]), (3, &json!(["dog"])));
        let found = get(&format!("/api/activity?{time}&step=2000&object=person")).await;
        let expected = json!([
            { "camera": "cam", "part": 0, "count": 1 },
            { "camera": "cam", "part": 1, "count": 1 },
        ]);
        assert_eq!(found["parts"], expected);
        for uri in [
            "/api/events/marks?camera=cam",
            "/api/events/marks?from=0&to=9000000000000",
            &format!("/api/activity?{time}&step=0"),
            &format!("/api/activity?from=0&to={}&step=1000", 86_400_000),
        ] {
            let status = f.get(uri).await.status;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        }
    }

    /// Answers like a language model and tells what it was asked.
    fn language_model(
        answers: Vec<(u16, serde_json::Value)>,
    ) -> (u16, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, content) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut line, mut length) = (String::new(), 0);
                while line != "\r\n" {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let line = line.to_lowercase();
                    if let Some(n) = line.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                sender.send(String::from_utf8(body).unwrap()).unwrap();
                std::thread::sleep(Duration::from_millis(600));
                let content = content.to_string();
                let body = json!({ "choices": [{ "message": { "content": content } }] });
                let body = body.to_string();
                let n = body.len();
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {n}\r\n");
                write!(stream, "{head}Connection: close\r\n\r\n{body}").unwrap();
            }
        });
        (port, asked)
    }

    #[tokio::test]
    async fn what_happened_is_summed_up_once() {
        let one = |line, text: &str| json!({ "highlights": [{ "line": line, "text": text }] });
        let answers = vec![
            (500, one(1, "")),
            (200, one(2, "A dog.")),
            (200, one(1, "A man.")),
        ];
        let (port, asked) = language_model(answers);
        let f = Fixture::new(&format!("[describe]\nserver='http://127.0.0.1:{port}'"));
        add_events(&f);
        let file = f.dir.path().join("events.db");
        let describe = |id, text: &str| {
            let (text, confirmed) = (text.to_owned(), true);
            let description = events::Description { text, confirmed };
            let mut db = Events::open(&file).unwrap();
            db.described(id, Some(&description), None).unwrap();
        };
        let uri = format!("/api/summary?from={}&to={}", T0 - 1000, T0 + 4_000_000);
        let get = async || {
            let a = f.get(&uri).await;
            let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
            let list = value["highlights"].as_array().cloned().unwrap_or_default();
            let list = list
                .iter()
                .map(|h| (h["event"]["id"].clone(), h["text"].clone()));
            (a.status, list.collect::<Vec<_>>())
        };
        describe(1, "A man with a box.");
        describe(2, "A brown dog.");
        // So few need no summary.
        assert_eq!(get().await, (StatusCode::OK, vec![]));
        assert!(asked.try_recv().is_err());
        let mut db = Events::open(&file).unwrap();
        let mut later = db.get(1).unwrap().unwrap();
        (later.id, later.start_ms, later.last_ms) = (77, T0 + 3_000_000, T0 + 3_001_000);
        (later.end_ms, later.description) = (Some(later.last_ms), None);
        db.apply(&[events::Change::Event(later)]).unwrap();
        drop(db);
        describe(77, "A woman.");
        // A model that fails is asked again the next time.
        assert_eq!(get().await.0, StatusCode::SERVICE_UNAVAILABLE);
        let dog = (StatusCode::OK, vec![(json!(2), json!("A dog"))]);
        assert_eq!(get().await, dog);
        assert_eq!(get().await, dog);
        assert_eq!(asked.try_iter().count(), 2, "remembered");
        describe(77, "A woman with a bag.");
        assert_eq!(get().await.1, [(json!(1), json!("A man"))]);
        let question = asked.try_recv().unwrap();
        assert!(
            question.contains("person: A woman with a bag."),
            "{question}"
        );
        for bad in ["from=2&to=1", "from=0&to=9000000000", "from=0"] {
            let status = f.get(&format!("/api/summary?{bad}")).await.status;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
        }
        let without = Fixture::new("");
        assert_eq!(without.get(&uri).await.status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn only_what_was_chosen_is_summed_up() {
        let answer = json!({ "highlights": [{ "line": 1, "text": "A man." }] });
        let (port, asked) = language_model(vec![(200, answer)]);
        let f = Fixture::new(&format!("[describe]\nserver='http://127.0.0.1:{port}'"));
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let first = db.get(1).unwrap().unwrap();
        let day = |n: i64| T0 + n * DAY_MS;
        for id in 100..200 {
            // Five each day, every second one at another place.
            let start_ms = day(id / 5) + (id % 5) * 3_600_000;
            let event = events::Event {
                id,
                start_ms,
                last_ms: start_ms,
                end_ms: Some(start_ms),
                camera: if id % 2 == 0 { "cam" } else { "gone" }.into(),
                ..first.clone()
            };
            db.apply(&[events::Change::Event(event)]).unwrap();
            let (text, confirmed) = (format!("Person {id}."), true);
            let description = events::Description { text, confirmed };
            db.described(id, Some(&description), None).unwrap();
        }
        let get = async |query: &str| f.get(&format!("/api/summary?{query}")).await;
        // The first two hours of three days.
        let evenings = |n| format!("{}-{}", day(n), day(n) + 7_300_000);
        let evenings: Vec<_> = (25..28).map(evenings).collect();
        let query = format!("camera=cam&object=person&periods={}", evenings.join(","));
        let a = get(&query).await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.body);
        let question = asked.try_recv().unwrap();
        let read = (100..200).filter(|id| question.contains(&format!("Person {id}.")));
        assert_eq!(read.collect::<Vec<_>>(), [126, 130, 132, 136]);
        let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
        assert_eq!(value["left_out"], false);
        for bad in [
            format!("periods={}-{}", day(25), day(34)),
            "camera=cam".into(),
            format!("periods={}-{}&after=1-1", day(25), day(26)),
        ] {
            assert_eq!(get(&bad).await.status, StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_long_time_is_read_as_a_whole() {
        let which = |lines: &[usize]| json!({ "lines": lines });
        let last = json!({ "highlights": [{ "line": 1, "text": "The first." }] });
        let (port, asked) = language_model(vec![
            (200, which(&[1, 5, 99])),
            (200, which(&[2])),
            (200, which(&[3])),
            (500, last.clone()),
            (200, last),
        ]);
        let f = Fixture::new(&format!("[describe]\nserver='http://127.0.0.1:{port}'"));
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let first = db.get(1).unwrap().unwrap();
        // 100 visits of six events each, more than are read at once.
        for n in 0..600 {
            let id = 1000 + n;
            let start_ms = T0 + 10_000_000 + (n / 6) * 3_600_000 + (n % 6) * 60_000;
            let event = events::Event {
                id,
                start_ms,
                last_ms: start_ms,
                end_ms: Some(start_ms),
                score: if n % 6 == 0 { 0.9 } else { 0.5 },
                ..first.clone()
            };
            db.apply(&[events::Change::Event(event)]).unwrap();
            let (text, confirmed) = (format!("Person {id}."), true);
            let description = events::Description { text, confirmed };
            db.described(id, Some(&description), None).unwrap();
        }
        let uri = format!(
            "/api/summary?from={}&to={}",
            T0 + 5_000_000,
            T0 + 7 * DAY_MS
        );
        assert_eq!(f.get(&uri).await.status, StatusCode::SERVICE_UNAVAILABLE);
        let parts: Vec<_> = asked.try_iter().collect();
        assert_eq!(parts.len(), 4);
        for id in (1000..1000 + 96 * 6).step_by(6) {
            let read = parts[..3]
                .iter()
                .filter(|q| q.contains(&format!("Person {id}.")));
            assert_eq!(read.count(), 1, "{id}");
        }
        // What was read is not read again.
        let a = f.get(&uri).await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.body);
        let parts: Vec<_> = asked.try_iter().collect();
        assert_eq!(parts.len(), 1);
        // The last part is so short that all of it stays.
        assert_eq!(parts[0].matches("Person ").count(), 8, "{}", parts[0]);
        let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
        assert_eq!(value["highlights"][0]["text"], "The first");
        assert_eq!(value["highlights"][0]["event"]["id"], 1000);
        assert_eq!(value["left_out"], false);
    }

    #[tokio::test]
    async fn a_question_goes_on_without_whoever_asked() {
        let answer = json!({ "highlights": [{ "line": 1, "text": "A man." }] });
        let (port, asked) = language_model(vec![(200, answer.clone()), (200, answer)]);
        let f = Fixture::new(&format!("[describe]\nserver='http://127.0.0.1:{port}'"));
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        add_events(&f);
        let first = db.get(1).unwrap().unwrap();
        for id in 100..110 {
            let start_ms = T0 + id * 10_000_000;
            let (last_ms, end_ms) = (start_ms, Some(start_ms));
            let event = events::Event {
                id,
                start_ms,
                last_ms,
                end_ms,
                ..first.clone()
            };
            db.apply(&[events::Change::Event(event)]).unwrap();
            let (text, confirmed) = (format!("Person {id}."), true);
            let description = events::Description { text, confirmed };
            db.described(id, Some(&description), None).unwrap();
        }
        let from = T0 + 999_000_000;
        let uri = format!("/api/summary?from={from}&to={}", from + 90_000_000);
        // The page gives up while the model is still thinking.
        let given_up = tokio::time::timeout(Duration::from_millis(400), f.get(&uri)).await;
        let quick = given_up.is_ok();
        assert_eq!(f.get(&uri).await.status, StatusCode::OK);
        assert!(!quick, "the model has to be slow here");
        assert_eq!(asked.try_iter().count(), 1);
    }

    #[tokio::test]
    async fn events_of_removed_cameras_are_not_new() {
        let f = Fixture::new("");
        add_events(&f);
        let count = async || {
            let body = f.get("/api/cameras").await.body;
            let value: serde_json::Value = serde_json::from_str(&body).unwrap();
            value["new"]["count"].as_i64().unwrap()
        };
        f.app.seen.set("", T0 - 1);
        let before = count().await;
        assert!(before > 0);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let mut event = db.get(1).unwrap().unwrap();
        (event.id, event.camera) = (900, "gone".into());
        db.apply(&[events::Change::Event(event)]).unwrap();
        assert_eq!(count().await, before);
    }

    #[tokio::test]
    async fn drawn_pictures_wait_for_their_turn() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let f = Fixture::new("");
        add_events(&f);
        let listener = tokio::net::UnixListener::bind(f.dir.path().join("questions.sock")).unwrap();
        let (open, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (now, highest) = (open.clone(), most.clone());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (now, highest) = (now.clone(), highest.clone());
                tokio::spawn(async move {
                    highest.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    let mut question = Vec::new();
                    stream.read_to_end(&mut question).await.unwrap();
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    now.fetch_sub(1, Ordering::SeqCst);
                    let answer = br#"{"vector":[0.0,1.0]}"#;
                    stream.write_all(answer).await.unwrap();
                });
            }
        });
        let json = [("content-type", "image/jpeg")];
        let one = || f.send("POST", "/api/events/alike", &json, "\u{7f}");
        // Not a picture at all, so nobody is asked.
        assert_eq!(one().await.status, StatusCode::BAD_REQUEST);
        let asks = (0..6).map(|_| {
            let router = f.router.clone();
            let request = Request::builder()
                .method("POST")
                .uri("/api/events/alike")
                .header("host", "localhost")
                .header("content-type", "image/jpeg")
                .body(Body::from(&b"\xff\xd8\xffdog"[..]))
                .unwrap();
            tokio::spawn(async move { router.oneshot(request).await.unwrap().status() })
        });
        for ask in asks.collect::<Vec<_>>() {
            assert_eq!(ask.await.unwrap(), StatusCode::OK);
        }
        let most = most.load(Ordering::SeqCst);
        assert!((1..=2).contains(&most), "{most} at once");
    }

    #[tokio::test]
    async fn the_day_is_told_with_numbers_highlights_and_gaps() {
        const HOUR: i64 = 3_600_000;
        let answer = json!({ "highlights": [{ "line": 2, "text": "A man with a box" }] });
        let (model, _asked) = language_model(vec![(200, answer)]);
        let f = Fixture::new(&format!(
            "[describe]\nserver='http://127.0.0.1:{model}'\n\
             [[notify]]\nname='phone'\nurl='http://127.0.0.1:9/hunter2'\ndaily='07:00'\n\
             [[camera]]\nname='yard'\ntitle='Yard'\nmain='rtsp://10.9.8.7/y'\nsub='rtsp://10.9.8.7/z'"
        ));
        let config = f.app.config();
        let now = now_ms();
        let segment = |start_ms: i64| Segment {
            camera: "yard".into(),
            start_ms,
            duration_ms: 10_000,
            done: true,
            ..Segment::default()
        };
        let mut index = Index::open(&config.storage.recorder_db()).unwrap();
        // Nothing for a quarter of an hour. `cam` has something from long ago only.
        let from = now - HOUR;
        let half = (0..90).map(|i| segment(from + i * 10_000));
        let rest = (180..359).map(|i| segment(from + i * 10_000));
        index.save(&half.chain(rest).collect::<Vec<_>>()).unwrap();
        let recorder = index::RecorderStatus {
            heartbeat_ms: now,
            ..Default::default()
        };
        let status = |state, ago: i64| index::CameraStatus {
            state,
            last_frame_ms: Some(now - ago),
            ..Default::default()
        };
        // One is only connecting again.
        let cameras = [
            ("cam".to_owned(), status(index::State::Waiting, HOUR)),
            ("yard".to_owned(), status(index::State::Waiting, 5000)),
        ];
        index.save_status(&recorder, &cameras).unwrap();
        let mut db = Events::open(&config.storage.events_db()).unwrap();
        for id in 1..=5 {
            // The first began on the day before.
            let start_ms = now - 25 * HOUR + (id - 1) * 2 * HOUR;
            db.apply(&[events::Change::Event(events::Event {
                id,
                camera: "yard".into(),
                object: Object::Person,
                start_ms,
                last_ms: start_ms + 90 * 60_000,
                end_ms: Some(start_ms + 90 * 60_000),
                score: 0.9,
                best_ms: start_ms,
                area: events::Area::default(),
                zones: vec![],
                speed: None,
                description: None,
                recognised: events::Recognised::default(),
            })])
            .unwrap();
            let (text, confirmed) = (format!("Person {id}."), id != 5);
            let description = events::Description { text, confirmed };
            db.described(id, Some(&description), None).unwrap();
        }
        let due = notify::Due {
            rule: config.notify[0].clone(),
            from_ms: now - DAY_MS,
            to_ms: now,
        };
        let day = daily::look(&f.app, &config, &due).await;
        assert_eq!(
            day.broken,
            ["Gate is not being recorded", "Detection does not work"]
        );
        let ids = day.seen.iter().flatten().map(|e| e.id);
        assert_eq!(
            ids.collect::<Vec<_>>(),
            [2, 3, 4],
            "in order, without doubts"
        );
        let (text, event) = &day.highlights[0];
        assert_eq!((text.as_str(), event.id), ("A man with a box", 3));
        assert_eq!(day.missing[1], ("Gate".into(), DAY_MS));
        let (yard, missing) = &day.missing[0];
        // The last ten seconds are not there either.
        assert_eq!((yard.as_str(), *missing), ("Yard", 910_000));

        // Only what the rule is about.
        let mut dogs = due.clone();
        dogs.rule.cameras = vec!["yard".into()];
        dogs.rule.objects = vec![Object::Dog];
        let day = daily::look(&f.app, &config, &dogs).await;
        assert_eq!(day.broken, ["Detection does not work"]);
        assert_eq!((day.missing.len(), day.seen), (1, Some(vec![])));
        // Its camera was removed. The others are none of its business.
        dogs.rule.cameras = vec!["gone".into()];
        let day = daily::look(&f.app, &config, &dogs).await;
        assert_eq!(day.broken, ["None of its cameras is in use"]);
        // The same for a group without cameras.
        (dogs.rule.cameras, dogs.rule.groups) = (vec![], vec!["Gone".into()]);
        let day = daily::look(&f.app, &config, &dogs).await;
        assert_eq!(day.broken, ["None of its cameras is in use"]);
        assert_eq!((day.missing.len(), day.seen), (0, None));
        // Whoever has just begun is not broken.
        let begins = index::RecorderStatus {
            started_ms: now - 5000,
            ..recorder
        };
        index.save_status(&begins, &cameras).unwrap();
        let analyzer = events::AnalyzerStatus {
            started_ms: now - 5000,
            heartbeat_ms: now,
            ..Default::default()
        };
        db.save_status(&analyzer, &[]).unwrap();
        let day = daily::look(&f.app, &config, &due).await;
        assert_eq!(day.broken, [""; 0]);

        // On demand, and the address is not told if it fails.
        let uri = "/api/settings/messages/phone/day";
        let (code, answer) = ask(&f, "POST", uri, json!(null)).await;
        assert_eq!(code, 400);
        assert!(answer["error"].as_str().unwrap().contains("reached"));
    }

    #[tokio::test]
    async fn a_summary_tells_nothing_of_hidden_cameras() {
        let answer = json!({ "highlights": [{ "line": 1, "text": "Somebody" }] });
        let (port, asked) = language_model(vec![(200, answer)]);
        let hash = hash_password("pw").unwrap();
        let f = Fixture::new(&format!(
            "[describe]\nserver='http://127.0.0.1:{port}'\n\
             [[api.user]]\nname='eva'\npassword_hash='{hash}'\n\
             [[api.user]]\nname='ben'\npassword_hash='{hash}'\nrole='viewer'\ncameras=['yard']\n\
             [[camera]]\nname='yard'\ntitle='Yard'\nmain='rtsp://10.9.8.7/y'"
        ));
        let mut db = Events::open(&f.app.config().storage.events_db()).unwrap();
        for id in 1..=8 {
            let start_ms = T0 + id * 1_000_000;
            db.apply(&[events::Change::Event(events::Event {
                id,
                // Two of the yard are too few for a summary.
                camera: if id <= 2 { "yard" } else { "cam" }.into(),
                object: Object::Person,
                start_ms,
                last_ms: start_ms,
                end_ms: Some(start_ms),
                score: 0.9,
                best_ms: start_ms,
                area: events::Area::default(),
                zones: vec![],
                speed: None,
                description: None,
                recognised: events::Recognised::default(),
            })])
            .unwrap();
            let (text, confirmed) = (format!("Person {id}."), true);
            let description = events::Description { text, confirmed };
            db.described(id, Some(&description), None).unwrap();
        }
        let get = async |name: &str| {
            let cookie = f.app.logins.open(name).unwrap();
            let cookie = cookie.split(';').next().unwrap();
            let uri = format!("/api/summary?from={T0}&to={}", T0 + 9_000_000);
            f.send("GET", &uri, &[("cookie", cookie)], "").await
        };
        let ben = get("ben").await;
        assert_eq!(
            (ben.status, ben.body.as_str()),
            (StatusCode::OK, r#"{"highlights":[]}"#)
        );
        assert!(asked.try_recv().is_err());
        assert_eq!(get("eva").await.status, StatusCode::OK);
        assert!(asked.try_recv().unwrap().contains("Person 8."));
    }

    #[tokio::test]
    async fn words_are_found_in_descriptions() {
        let f = Fixture::new("");
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        for (id, text) in [
            (1, "A man carrying two red backpacks."),
            (2, "A dog beside a car, 100% wet."),
        ] {
            let text = text.to_owned();
            let confirmed = true;
            db.described(id, Some(&events::Description { text, confirmed }), None)
                .unwrap();
        }
        let ids = async |words: &str| {
            let a = f.get(&format!("/api/events?words={words}")).await;
            assert_eq!(a.status, StatusCode::OK, "{words}: {}", a.body);
            let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
            let list = value["events"].as_array().unwrap().iter();
            list.map(|e| e["id"].as_i64().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(ids("Red+backpack").await, [1]);
        assert_eq!(ids("backpacks").await, [1]);
        // Not "carrying".
        assert_eq!(ids("car").await, [2]);
        assert_eq!(ids("a+cars").await, [2]);
        for nothing in ["red+dog", "%25", "with+the", "ca_"] {
            assert_eq!(ids(nothing).await, [0; 0], "{nothing}");
        }
        // A long question is cut, not refused.
        assert_eq!(ids("red+red+red+red+red+red+red+red+dog").await, [1]);
    }

    /// Plays the analysis: a question about a dog looks like the second event.
    fn answer_questions(f: &Fixture) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let socket = f.dir.path().join("questions.sock");
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut question = Vec::new();
                stream.read_to_end(&mut question).await.unwrap();
                let answer: &[u8] = match question.as_slice() {
                    b"brown dog" | b"\xff\xd8dog" => br#"{"vector":[0.0,1.0]}"#,
                    b"nonsense" => b"{",
                    _ => br#"{"error":"broken"}"#,
                };
                stream.write_all(answer).await.unwrap();
            }
        });
    }

    #[tokio::test]
    async fn events_can_be_found_by_a_description() {
        let f = Fixture::new("");
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let pictures: Vec<_> = (1..=3)
            .map(|id| events::Change::Picture(id, false, vec![id as u8]))
            .collect();
        db.apply(&pictures).unwrap();
        let waiting = db.pictures(9).unwrap();
        let learned: Vec<_> = waiting
            .into_iter()
            .map(|p| {
                let vector = [vec![1.0, 0.0], vec![0.1, 0.9], vec![0.8, 0.5]];
                let vector = vector[p.event as usize - 1].clone();
                (p, Some(vector))
            })
            .collect();
        db.understood(&learned).unwrap();
        let dog = "/api/events?text=brown+dog";
        // Without the analysis the rest goes on working.
        let a = f.get(dog).await;
        assert_eq!(a.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(f.get("/api/events?text=+").await.status, StatusCode::OK);
        answer_questions(&f);
        let ids = async |uri: &str| {
            let a = f.get(uri).await;
            assert_eq!(a.status, StatusCode::OK, "{uri}: {}", a.body);
            let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
            assert!(value["next"].is_null());
            let list = value["events"].as_array().unwrap().iter();
            list.map(|e| (e["id"].as_i64().unwrap(), e["likeness"].as_f64().unwrap()))
                .collect::<Vec<_>>()
        };
        let found = ids(dog).await;
        assert_eq!([found[0].0, found[1].0, found[2].0], [2, 3, 1]);
        assert!(found[0].1 > 0.85 && found[2].1 < 0.05);
        let found = ids(&format!("{dog}&object=person&limit=1")).await;
        assert_eq!((found.len(), found[0].0), (1, 3));
        for text in ["nonsense", "other"] {
            let a = f.get(&format!("/api/events?text={text}")).await;
            assert_eq!(a.status, StatusCode::SERVICE_UNAVAILABLE);
            assert!(!a.body.contains("broken"));
        }
        // The first of them is most like the third.
        let found = ids("/api/events?like=1").await;
        assert_eq!((found.len(), found[0].0, found[1].0), (2, 3, 2));
        assert_eq!(ids("/api/events?like=1&object=dog").await.len(), 1);
        let a = f.get("/api/events?like=77").await;
        assert_eq!(a.status, StatusCode::CONFLICT);
        // Not like the second one, so what looks like both comes later.
        let found = ids("/api/events?like=1&unlike=2").await;
        assert_eq!(found.iter().map(|f| f.0).collect::<Vec<_>>(), [3]);
        assert!(found[0].1 < 0.8, "{found:?}");
        for wrong in ["like=x", "like=1&unlike=,-", "like=1,2,"] {
            let a = f.get(&format!("/api/events?{wrong}")).await;
            let good = wrong.ends_with("2,");
            assert_eq!(a.status == StatusCode::OK, good, "{wrong}");
        }
        let picture = async |query: &str, picture: &str| {
            let uri = format!("/api/events/alike?{query}");
            let headers = [("content-type", "image/jpeg")];
            let body = [&question::JPEG, picture.as_bytes()].concat();
            f.send("POST", &uri, &headers, body).await
        };
        let a = picture("object=dog", "dog").await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.body);
        let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
        assert_eq!(value["events"][0]["id"], 2);
        assert_eq!(value["events"].as_array().unwrap().len(), 1);
        let a = picture("", "cat").await;
        assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY);
        let headers = [("content-type", "image/jpeg")];
        let a = f.send("POST", "/api/events/alike", &headers, "GIF").await;
        assert_eq!(a.status, StatusCode::BAD_REQUEST);
        let a = f.get("/api/events?like=1&before=1-1").await;
        assert_eq!(a.status, StatusCode::BAD_REQUEST);
        let long = "x".repeat(301);
        for query in [format!("text={long}"), "text=dog&before=1-1".into()] {
            let a = f.get(&format!("/api/events?{query}")).await;
            assert_eq!(a.status, StatusCode::BAD_REQUEST);
        }
    }

    #[tokio::test]
    async fn one_event_has_its_way_and_picture() {
        let f = Fixture::new("");
        add_events(&f);
        let a = f.get("/api/events/2").await;
        let value: serde_json::Value = serde_json::from_str(&a.body).unwrap();
        assert_eq!(value["event"]["object"], "dog");
        assert_eq!(value["points"][0]["time_ms"], T0 + 2000);
        let picture = f.get("/api/events/2/thumbnail.jpg").await;
        assert_eq!(picture.body, "jpeg");
        assert_eq!(picture.headers["content-type"], "image/jpeg");
        assert_eq!(picture.headers["cache-control"], "private, max-age=86400");
        // A better one may still come.
        let open = f.get("/api/events/3/thumbnail.jpg").await;
        assert_eq!(open.headers["cache-control"], "no-cache");
        for uri in ["/api/events/9", "/api/events/9/thumbnail.jpg"] {
            assert_eq!(f.get(uri).await.status, StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn people_and_plates_get_names() {
        let f = Fixture::new("");
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let face = events::FaceSeen {
            time_ms: T0,
            jpeg: b"face".to_vec(),
            vector: vec![1.0],
            quality: 0.5,
            person: None,
            likeness: 0.0,
        };
        let plate = events::PlateSeen {
            time_ms: T0,
            jpeg: b"plate".to_vec(),
            text: "1ABO234".into(),
            sure: 0.9,
            votes: 0.9,
        };
        let look = events::Look {
            ended: true,
            ..Default::default()
        };
        let with_face = events::Look {
            face: Some(face),
            ..look.clone()
        };
        let with_plate = events::Look {
            plate: Some(plate),
            ..look
        };
        db.looked(1, None, &with_face).unwrap();
        db.looked(3, None, &with_plate).unwrap();
        let get = async |uri: &str| {
            let a = f.get(uri).await;
            assert_eq!(a.status, StatusCode::OK, "{uri}: {}", a.body);
            serde_json::from_str::<serde_json::Value>(&a.body).unwrap()
        };
        let ids = async |query: &str| {
            let found = get(&format!("/api/events?{query}")).await;
            let list = found["events"].as_array().unwrap().iter();
            list.map(|e| e["id"].as_i64().unwrap()).collect::<Vec<_>>()
        };
        // Before the first name there is no file with names.
        assert_eq!(get("/api/people").await["people"], json!([]));
        assert_eq!(ids("person=unknown").await, [1]);
        assert_eq!(ids("person=clear").await, [0; 0], "blurred");
        assert_eq!(ids("plate=ab0").await, [3]);
        assert_eq!(ids("plate=xy").await, [0; 0]);
        assert_eq!(
            f.get("/api/events?person=x").await.status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(f.get("/api/events/1/face.jpg").await.body, "face");
        assert_eq!(f.get("/api/events/3/plate.jpg").await.body, "plate");
        let missing = f.get("/api/events/2/face.jpg").await.status;
        assert_eq!(missing, StatusCode::NOT_FOUND);

        let send = async |method: &str, uri: &str, body: &str| {
            let kind = [("content-type", "application/json")];
            let a = f.send(method, uri, &kind, body).await;
            (a.status.as_u16(), a.body)
        };
        let (status, body) = send("POST", "/api/people", r#"{"name":"  Anna  K. "}"#).await;
        assert_eq!((status, body.as_str()), (201, r#"{"id":1}"#));
        for bad in [
            r#"{"name":" "}"#,
            &json!({"name": "x".repeat(61)}).to_string(),
        ] {
            assert_eq!(send("POST", "/api/people", bad).await.0, 400);
        }
        send("POST", "/api/people", r#"{"name":"Ben"}"#).await;
        assert_eq!(
            send("PATCH", "/api/people/2", r#"{"name":"anna k."}"#)
                .await
                .0,
            409
        );
        assert_eq!(
            send("PATCH", "/api/people/9", r#"{"name":"Eva"}"#).await.0,
            404
        );
        assert_eq!(
            send("POST", "/api/people/1/face", r#"{"event":1}"#).await.0,
            201
        );
        assert_eq!(
            send("POST", "/api/people/1/face", r#"{"event":2}"#).await.0,
            404
        );
        assert_eq!(
            send("POST", "/api/people/9/face", r#"{"event":1}"#).await.0,
            404
        );
        assert_eq!(send("POST", "/api/people/1/picture", "GIF89").await.0, 400);
        assert_eq!(f.get("/api/faces/1").await.body, "face");
        assert_eq!(
            send("PUT", "/api/plates/1ab%200234", r#"{"name":"Our car"}"#)
                .await
                .0,
            204
        );
        assert_eq!(
            send("PUT", "/api/plates/!", r#"{"name":"Our car"}"#)
                .await
                .0,
            400
        );

        // A cat has a name of its own, and is not a person.
        let new = r#"{"name":"Tom","pet":true}"#;
        assert_eq!(send("POST", "/api/people", new).await.0, 201);
        let known = get("/api/people").await["people"].clone();
        assert_eq!(
            (&known[0]["pet"], &known[2]["pet"]),
            (&json!(false), &json!(true))
        );
        let as_person = r#"{"name":"tom"}"#;
        assert_eq!(send("POST", "/api/people", as_person).await.0, 409);
        let this = r#"{"event":1}"#;
        assert_eq!(send("POST", "/api/people/3/face", this).await.0, 400);

        // What the analysis does then.
        db.who_is_who(false, |_, _| (Some(1), 0.9)).unwrap();
        let event = get("/api/events/1").await["event"]["recognised"].clone();
        assert_eq!(
            (&event["person"], &event["name"]),
            (&json!(1), &json!("Anna K."))
        );
        assert_eq!(ids("person=1,2").await, [1]);
        let list = get("/api/events").await;
        assert_eq!(list["events"][0]["recognised"]["plate_name"], "Our car");
        let known = get("/api/people").await;
        assert_eq!(known["people"][0]["pictures"], json!([1]));
        assert_eq!(
            known["plates"],
            json!([{ "text": "1AB 0234", "name": "Our car" }])
        );

        // A face that is worth nothing is gone at once, also before the analysis deletes it.
        let face = || async { get("/api/events/1").await["event"]["recognised"]["face"].clone() };
        assert_eq!(face().await, true);
        assert_eq!(send("DELETE", "/api/events/1/face.jpg", "").await.0, 204);
        assert_eq!(face().await, false);
        assert_eq!(send("DELETE", "/api/events/99/face.jpg", "").await.0, 404);

        assert_eq!(send("DELETE", "/api/faces/1", "").await.0, 204);
        assert_eq!(send("DELETE", "/api/people/1", "").await.0, 204);
        assert_eq!(send("DELETE", "/api/people/1", "").await.0, 404);
        assert_eq!(send("DELETE", "/api/plates/1ABO234", "").await.0, 204);
        assert!(get("/api/events/1").await["event"]["recognised"]["name"].is_null());
    }

    #[tokio::test]
    async fn metrics_cover_recording_and_analysis() {
        let f = Fixture::new("");
        let mut status = events::DetectStatus {
            state: DetectState::Running,
            received: 70,
            ..Default::default()
        };
        status.dropped_late = 3;
        let mut analyzer = events::AnalyzerStatus {
            heartbeat_ms: now_ms(),
            inferences: 12,
            ..Default::default()
        };
        analyzer.search.waiting = 7;
        analyzer.describe.described = 5;
        analyzer.describe.doubtful = 2;
        analyzer.describe.wanted = true;
        analyzer.stored.add(0.12);
        analyzer.stored.add(9.0);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        db.save_status(&analyzer, &[("cam".into(), status)])
            .unwrap();
        let text = f.get("/metrics").await.body;
        for line in [
            "nvr_recorder_up 0",
            "nvr_analyzer_up 1",
            "nvr_inferences_total 12",
            "nvr_search_waiting_pictures 7",
            "nvr_describe_working 1",
            "nvr_describe_events_total{result=\"confirmed\"} 3",
            "nvr_describe_events_total{result=\"doubtful\"} 2",
            "nvr_camera_frames_total{camera=\"cam\"} 0",
            "nvr_detect_running{camera=\"cam\"} 1",
            "nvr_detect_frames_total{camera=\"cam\",stage=\"received\"} 70",
            "nvr_detect_dropped_frames_total{camera=\"cam\",reason=\"late\"} 3",
            "nvr_detection_stored_seconds_bucket{le=\"0.1\"} 0",
            "nvr_detection_stored_seconds_bucket{le=\"0.15\"} 1",
            "nvr_detection_stored_seconds_bucket{le=\"5\"} 1",
            "nvr_detection_stored_seconds_bucket{le=\"+Inf\"} 2",
            "nvr_detection_stored_seconds_count 2",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} is not in\n{text}");
        }
        for secret in ["hunter2", "10.9.8.7"] {
            assert!(!text.contains(secret));
        }
    }

    #[test]
    fn the_overview_asks_only_for_what_there_is() {
        let root = FilePath::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let has = include_str!("metrics.rs");
        let begins = format!("{}_", config::APP_NAME);
        let mut found = 0;
        for file in [
            "monitoring/grafana.json",
            "monitoring/alerts.yml",
            "monitoring/alerts.test.yml",
            "testbed/monitoring.py",
        ] {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            let words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            for name in words.filter_map(|w| w.strip_prefix(&begins)) {
                let name = name.trim_end_matches("_bucket").trim_end_matches("_count");
                assert!(has.contains(&format!("\"{name}\"")), "{name} in {file}");
                found += 1;
            }
        }
        assert!(found > 50, "{found}");
    }

    #[tokio::test]
    async fn tells_what_the_recordings_take() {
        let f = Fixture::new("keep_days=30\nmax_gb=2");
        // Of a camera that was removed from the configuration.
        let old = Segment {
            camera: "old".into(),
            start_ms: now_ms() - 60_000,
            bytes: 500,
            ..Segment::default()
        };
        let mut index = Index::open(&f.dir.path().join("recorder.db")).unwrap();
        index.save([&old]).unwrap();
        let a: serde_json::Value = serde_json::from_str(&f.get("/api/storage").await.body).unwrap();
        assert_eq!(a["max_bytes"], 2_000_000_000_u64);
        let of = |i: usize| {
            let c = &a["cameras"][i];
            let number = |name: &str| c[name].as_f64();
            (
                c["title"].as_str().map(str::to_owned),
                number("bytes"),
                number("day_bytes"),
                number("keep_days"),
            )
        };
        assert_eq!(
            of(0),
            (Some("Gate".into()), Some(1000.0), Some(0.0), Some(30.0))
        );
        assert_eq!(of(1), (None, Some(500.0), Some(500.0), Some(30.0)));
    }

    #[tokio::test]
    async fn shows_the_areas_of_a_camera() {
        let camera = "[[camera]]\nname='yard'\nmain='rtsp://h/1'\nsub='rtsp://h/2'\n\
                      [camera.detect]\n\
                      zones=[{name='gate', area=[[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]}]";
        let f = Fixture::new(camera);
        let a = f.get("/api/cameras/yard/areas").await;
        let area = [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]];
        let wanted = json!({
            "zones": [{ "name": "gate", "area": area }],
            "masks": [],
            "ignore": [],
            "only_zones": false,
        });
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&a.body).unwrap(),
            wanted
        );
        let none = f.get("/api/cameras/other/areas").await;
        assert_eq!(none.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn what_is_wrong_again_and_again_can_be_ignored() {
        let camera = "[[camera]]\nname='yard'\nmain='rtsp://h/1'\nsub='rtsp://h/2'";
        let f = Fixture::new(camera);
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let mut blanket = db.get(1).unwrap().unwrap();
        for id in 101..106 {
            (blanket.id, blanket.object) = (id, Object::Car);
            blanket.camera = "yard".into();
            blanket.start_ms = now_ms() - 1000 * id;
            blanket.last_ms = blanket.start_ms + 500;
            blanket.end_ms = Some(blanket.last_ms);
            let text = "A blanket on a bed.".to_owned();
            let confirmed = false;
            db.apply(&[events::Change::Event(blanket.clone())]).unwrap();
            db.described(id, Some(&events::Description { text, confirmed }), None)
                .unwrap();
        }
        drop(db);
        let found = f.get("/api/settings/mistakes").await;
        let found: serde_json::Value = serde_json::from_str(&found.body).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
        let m = &found[0];
        assert_eq!(
            (&m["camera"], &m["object"]),
            (&json!("yard"), &json!("car"))
        );
        assert_eq!(m["count"], 5);

        // The answer is saved as it is, and then nothing is left to suggest.
        let one = json!([{ "objects": m["objects"], "area": m["area"] }]);
        let patch = json!({ "detect": { "ignore": one } });
        let (status, after) = ask(&f, "PATCH", "/api/settings/cameras/yard", patch).await;
        assert_eq!(status, 200, "{after}");
        let areas = f.get("/api/cameras/yard/areas").await;
        let areas: serde_json::Value = serde_json::from_str(&areas.body).unwrap();
        assert_eq!(areas["ignore"][0]["objects"], m["objects"]);
        assert_eq!(f.get("/api/settings/mistakes").await.body, "[]");
    }

    #[tokio::test]
    async fn metrics_and_events_need_a_login_too() {
        let f = Fixture::new(&with_user());
        for path in [
            "/api/events",
            "/api/events?text=dog",
            "/api/events/1/thumbnail.jpg",
            "/api/storage",
            "/api/cameras/cam/areas",
            "/metrics",
        ] {
            let a = f.get(path).await;
            assert_eq!(a.status, StatusCode::UNAUTHORIZED, "{path}");
            assert!(!a.body.contains("nvr_"));
        }
        // eva:no and eva:pw
        for (given, status) in [("ZXZhOm5v", 401), ("ZXZhOnB3", 200), ("???", 401)] {
            let header = [("authorization", &*format!("Basic {given}"))];
            let a = f.send("GET", "/metrics", &header, "").await;
            assert_eq!(a.status.as_u16(), status);
            // Only for programs that measure.
            let a = f.send("GET", "/api/events", &header, "").await;
            assert_eq!(a.status, StatusCode::UNAUTHORIZED);
        }
    }

    /// Sends JSON and reads JSON.
    async fn ask(
        f: &Fixture,
        method: &str,
        uri: &str,
        body: serde_json::Value,
    ) -> (u16, serde_json::Value) {
        let json = [("content-type", "application/json")];
        let a = f.send(method, uri, &json, &body.to_string()).await;
        assert!(!a.body.contains("hunter2"), "{method} {uri}: {}", a.body);
        let value = serde_json::from_str(&a.body).unwrap_or_default();
        (a.status.as_u16(), value)
    }

    #[tokio::test]
    async fn go2rtc_answers_nobody_else() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 4096];
            let length = stream.read(&mut request).await.unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
            String::from_utf8_lossy(&request[..length]).into_owned()
        });
        let f = Fixture::new(&format!("[api]\ngo2rtc='http://127.0.0.1:{port}'\n"));
        let key = || {
            let text = std::fs::read_to_string(f.dir.path().join("go2rtc.json")).unwrap();
            let api = serde_json::from_str::<serde_json::Value>(&text).unwrap()["api"].take();
            // Otherwise it lets everybody in who is on the same computer.
            assert_eq!(api["local_auth"], true);
            let part = |name: &str| api[name].as_str().unwrap().to_owned();
            assert!(part("password").len() >= 32);
            format!("{}:{}", part("username"), part("password"))
        };
        let save = json!({ "storage": { "keep_days": 9 } });
        assert_eq!(ask(&f, "PATCH", "/api/settings", save).await.0, 200);
        let first = key();
        let request = asked.await.unwrap();
        assert!(request.starts_with("POST /api/restart "), "{request}");
        let login = base64::Engine::encode(&base64::prelude::BASE64_STANDARD, &first);
        let header = format!("Authorization: Basic {login}\r\n");
        assert!(request.contains(&header), "{request}");
        // A new one each time would interrupt the live view for nothing.
        let save = json!({ "storage": { "keep_days": 8 } });
        assert_eq!(ask(&f, "PATCH", "/api/settings", save).await.0, 200);
        assert_eq!(key(), first);
    }

    #[tokio::test]
    async fn cameras_are_managed_on_the_web() {
        let f = Fixture::new("");
        let list = "/api/settings/cameras";
        let (status, before) = ask(&f, "GET", list, json!(null)).await;
        assert_eq!(
            (status, &before["cameras"][0]["main"]),
            (200, &json!("rtsp://10.9.8.7/x"))
        );
        assert_eq!(before["cameras"][0]["username"], "user");

        let new = json!({ "name": "yard", "title": "Yard", "main": "rtsp://a:hunter2@10.1.1.1/m",
            "sub": "rtsp://10.1.1.1/s", "group": ["Outside"] });
        let (status, _) = ask(&f, "POST", list, new.clone()).await;
        assert_eq!(status, 200);
        let (status, again) = ask(&f, "POST", list, new).await;
        assert_eq!(status, 400);
        assert!(again["error"].as_str().unwrap().contains("used twice"));

        // Everything else sees it at once, and go2rtc gets its addresses.
        let overview: serde_json::Value =
            serde_json::from_str(&f.get("/api/cameras").await.body).unwrap();
        assert_eq!(overview["cameras"][1]["title"], "Yard");
        assert_eq!(overview["cameras"][1]["groups"], json!(["Outside"]));
        let go2rtc = std::fs::read_to_string(f.dir.path().join("go2rtc.json")).unwrap();
        assert!(go2rtc.contains("rtsp://a:hunter2@10.1.1.1/s"));

        let yard = format!("{list}/yard");
        let off = json!({ "detect": { "enabled": false } });
        let (_, after) = ask(&f, "PATCH", &yard, off).await;
        assert_eq!(after["cameras"][1]["detect"], json!({ "enabled": false }));
        assert_eq!(f.get("/api/cameras/yard/areas").await.status, 404);

        let (status, _) = ask(&f, "PUT", "/api/settings/order", json!(["yard", "cam"])).await;
        assert_eq!(status, 200);
        let groups = json!([{ "name": "Inside", "cameras": ["cam"] }]);
        let (_, after) = ask(&f, "PUT", "/api/settings/groups", groups).await;
        assert_eq!(after["cameras"][0]["name"], "yard");
        assert_eq!(after["cameras"][0]["groups"], json!([]));
        assert_eq!(after["cameras"][1]["groups"], json!(["Inside"]));

        // A message about a group must not fall silent because somebody tidies up.
        let alarm = json!({ "name": "alarm", "url": "http://127.0.0.1:9/x", "groups": ["Inside"] });
        let (status, _) = ask(&f, "POST", "/api/settings/messages", alarm).await;
        assert_eq!(status, 200);
        let groups = |name: &str, was: Option<&str>| json!([{ "name": name, "cameras": ["cam"], "was": was }]);
        let place = "/api/settings/groups";
        let (status, no) = ask(&f, "PUT", place, groups("House", None)).await;
        assert_eq!(status, 400);
        assert!(no["error"].as_str().unwrap().contains("\"alarm\""), "{no}");
        let (status, _) = ask(&f, "PUT", place, groups("House", Some("Inside"))).await;
        assert_eq!(status, 200);
        assert_eq!(f.app.config().notify[0].groups, ["House"]);

        // Also if the browser goes away while its turn has not come yet.
        let turn = f.app.changing.lock().await;
        let gone = ask(&f, "PUT", place, groups("Home", Some("House")));
        let soon = std::time::Duration::from_millis(300);
        assert!(tokio::time::timeout(soon, gone).await.is_err());
        drop(turn);
        for _ in 0..100 {
            if f.app.config().notify[0].groups == ["Home"] {
                break;
            }
            tokio::time::sleep(soon / 10).await;
        }
        let config = f.app.config();
        assert_eq!(config.notify[0].groups, ["Home"]);
        assert!(config.cameras.iter().any(|c| c.groups == ["Home"]));

        // Or while the camera is off: it comes back some day.
        let cam = format!("{list}/cam");
        for on in [false, true] {
            let (status, _) = ask(&f, "PATCH", &cam, json!({ "enabled": on })).await;
            assert_eq!(status, 200);
            let (status, _) = ask(&f, "PUT", place, json!([])).await;
            assert_eq!(status, 400);
        }

        assert_eq!(ask(&f, "DELETE", &yard, json!(null)).await.0, 200);
        assert_eq!(ask(&f, "DELETE", &yard, json!(null)).await.0, 400);
        // Its recordings stay until they are old.
        assert_eq!(
            ask(&f, "DELETE", &format!("{list}/cam"), json!(null))
                .await
                .0,
            200
        );
        assert!(f.dir.path().join("rec/cam").exists());
        let start = f
            .get(&format!(
                "/api/cameras/cam/recordings?from={T0}&to={}",
                T0 + 1
            ))
            .await;
        assert_eq!(start.status, 200);
    }

    #[tokio::test]
    async fn settings_need_the_login_and_reach_no_other_device() {
        let f = Fixture::new(&with_user());
        for (method, uri) in [
            ("GET", "/api/settings/cameras"),
            ("POST", "/api/settings/cameras"),
            ("PATCH", "/api/settings/cameras/cam"),
            ("DELETE", "/api/settings/cameras/cam"),
            ("PUT", "/api/settings/order"),
            ("GET", "/api/settings"),
            ("PATCH", "/api/settings"),
            ("PUT", "/api/settings/users/eva"),
            ("DELETE", "/api/settings/users/eva"),
            ("PUT", "/api/settings/groups"),
            ("POST", "/api/settings/try"),
            ("POST", "/api/settings/frigate"),
        ] {
            assert_eq!(
                ask(&f, method, uri, json!({})).await.0,
                401,
                "{method} {uri}"
            );
        }
        // The stored password must not travel to another address.
        let f = Fixture::new("");
        let camera = json!({ "main": "rtsp://127.0.0.1:9/x" });
        let trial = json!({ "name": "cam", "camera": camera });
        let (status, answer) = ask(&f, "POST", "/api/settings/try", trial).await;
        assert_eq!(status, 400);
        assert!(answer["error"].as_str().unwrap().contains("password again"));
        // A camera that is not there is an answer, not a mistake.
        let camera = json!({ "main": "rtsp://a:hunter2@127.0.0.1:9/x" });
        let (status, answer) =
            ask(&f, "POST", "/api/settings/try", json!({ "camera": camera })).await;
        assert_eq!(status, 200);
        assert!(
            answer["main"]["error"].is_string() && answer["sub"].is_null(),
            "{answer}"
        );
    }

    #[tokio::test]
    async fn everything_can_be_set_on_the_web() {
        let f = Fixture::new("[detect]\nenabled=false\n");
        let uri = "/api/settings";
        let (status, before) = ask(&f, "GET", uri, json!(null)).await;
        assert_eq!(status, 200);
        assert_eq!(before["values"], json!({ "detect": { "enabled": false } }));
        assert_eq!(before["defaults"]["storage"]["keep_days"], "auto");
        assert_eq!(before["users"], json!([]));

        let patch = json!({
            "storage": { "keep_days": 14, "keep_events_days": 60, "min_free_gb": 2 },
            "describe": { "server": "http://127.0.0.1:8081" },
        });
        let (status, after) = ask(&f, "PATCH", uri, patch).await;
        assert_eq!(status, 200, "{after}");
        assert_eq!(after["values"]["storage"]["keep_events_days"], 60);
        // It counts at once.
        let (_, storage) = ask(&f, "GET", "/api/storage", json!(null)).await;
        assert_eq!(storage["min_free_bytes"], 2_000_000_000_u64);
        assert_eq!(storage["cameras"][0]["keep_days"], 14.0);
        let (_, cameras) = ask(&f, "GET", "/api/settings/cameras", json!(null)).await;
        assert_eq!(cameras["defaults"]["keep_events_days"], 60.0);

        let (status, wrong) = ask(&f, "PATCH", uri, json!({"storage": {"keep_days": -4}})).await;
        assert!(status == 400 && wrong["error"].as_str().unwrap().contains("keep_days"));

        let much = json!({"storage": {"min_free_gb": 1e9}});
        let (status, wrong) = ask(&f, "PATCH", uri, much).await;
        assert!(status == 400 && wrong["error"].as_str().unwrap().contains("half"));

        // Whoever adds the first person has to log in from then on.
        let user = |name: &str| format!("/api/settings/users/{name}");
        let short = ask(&f, "PUT", &user("eva"), json!({ "password": "short" })).await;
        assert_eq!(short.0, 400);
        let made = ask(
            &f,
            "PUT",
            &user("eva"),
            json!({ "password": "long enough" }),
        )
        .await;
        let eva = json!([{ "name": "eva", "role": "admin", "cameras": null, "code": false, "passkeys": 0 }]);
        assert_eq!((made.0, &made.1["users"]), (200, &eva));
        assert!(!made.1.to_string().contains("argon"));
        assert_eq!(ask(&f, "GET", uri, json!(null)).await.0, 401);
    }

    /// Stands for the analysis: answers with these, one after another, and returns what
    /// was asked.
    fn draws(
        f: &Fixture,
        answers: Vec<&'static [u8]>,
    ) -> tokio::task::JoinHandle<Vec<serde_json::Value>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let socket = f.app.config().storage.pictures_socket();
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        tokio::spawn(async move {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut question = Vec::new();
                stream.read_to_end(&mut question).await.unwrap();
                asked.push(serde_json::from_slice(&question).unwrap());
                stream.write_all(answer).await.unwrap();
            }
            asked
        })
    }

    #[tokio::test]
    async fn a_picture_comes_from_the_analysis() {
        use base64::Engine;
        let yard = "[[camera]]\nname='yard'\nmain='rtsp://10.9.8.7/y'";
        let f = Fixture::new(&format!("{}\n{yard}", with_user()));
        let cookie = f.app.logins.open("eva").unwrap();
        let cookie = cookie.split(';').next().unwrap();
        let (ask, base) = (
            [("content-type", "application/json"), ("cookie", cookie)],
            "/api/cameras/cam/picture.jpg",
        );
        let wanted = json!({ "name": "wall", "reads": true, "cameras": ["cam"] }).to_string();
        let made = f.send("POST", "/api/settings/keys", &ask, &wanted).await;
        let made: serde_json::Value = serde_json::from_str(&made.body).unwrap();
        let both = format!("anybody:{}", made["key"].as_str().unwrap());
        let both = format!("Basic {}", base64::prelude::BASE64_STANDARD.encode(both));
        let get = async |uri: &str| f.send("GET", uri, &[("authorization", &both)], "").await;

        // The analysis does not run.
        assert_eq!(get(base).await.status, 503);
        let answers: Vec<&[u8]> = vec![
            b"\xff\xd8now",
            b"\xff\xd8then",
            br#"{"error":null}"#,
            br#"{"error":"broken"}"#,
        ];
        let asked = draws(&f, answers);
        let now = get(base).await;
        assert_eq!(
            (now.status.as_u16(), &now.headers["content-type"]),
            (200, &"image/jpeg".parse().unwrap())
        );
        assert!(now.body.ends_with("now"));
        assert!(
            get(&format!("{base}?at={T0}&size=640"))
                .await
                .body
                .ends_with("then")
        );
        assert_eq!(get(&format!("{base}?at=5")).await.status, 404);
        // The recording does not have the last seconds yet, so it is the picture of now.
        let just_now = format!("{base}?at={}", now_ms() - 1000);
        assert_eq!(get(&just_now).await.status, 503);
        let later = format!("{base}?at={}", now_ms() + 3_600_000);
        assert_eq!(get(&later).await.status, 404);
        let asked = asked.await.unwrap();
        assert_eq!(
            asked[0],
            json!({ "camera": "cam", "at": null, "size": 1280 })
        );
        assert_eq!(asked[1], json!({ "camera": "cam", "at": T0, "size": 640 }));
        assert_eq!(asked[3]["at"], serde_json::Value::Null);

        for (uri, status) in [
            ("/api/cameras/yard/picture.jpg", 404),
            ("/api/cameras/none/picture.jpg", 404),
            ("/api/cameras/cam/picture.jpg?at=-1", 400),
            ("/api/cameras/cam/picture.jpg?size=9000", 400),
        ] {
            assert_eq!(get(uri).await.status, status, "{uri}");
        }
        assert_eq!(f.send("GET", base, &[], "").await.status, 401);
    }

    #[tokio::test]
    async fn a_new_view_is_accepted_by_the_analysis() {
        let turns = "[[camera]]\nname='dome'\nmain='rtsp://10.9.8.7/y'\nsub='rtsp://10.9.8.7/z'\n\
                     username='me'\npassword='pw'\nptz_port=80\n\
                     [[camera]]\nname='yard'\nmain='rtsp://10.9.8.7/a'\nsub='rtsp://10.9.8.7/b'";
        let f = Fixture::new(&format!("{}\n{turns}", with_user()));
        let cookie = f.app.logins.open("eva").unwrap();
        let cookie = cookie.split(';').next().unwrap();
        let accept = async |camera: &str| {
            let uri = format!("/api/cameras/{camera}/view");
            let headers = [("content-type", "application/json"), ("cookie", cookie)];
            f.send("POST", &uri, &headers, "").await.status.as_u16()
        };
        assert_eq!(accept("yard").await, 503, "the analysis does not run");
        let answers: Vec<&[u8]> = vec![br#"{"error":null}"#, br#"{"error":"no"}"#];
        let asked = draws(&f, answers);
        assert_eq!(accept("yard").await, 204);
        assert_eq!(accept("yard").await, 503);
        assert_eq!(accept("cam").await, 404, "nothing is looked for there");
        assert_eq!(accept("dome").await, 404, "it turns all the time");
        assert_eq!(accept("none").await, 404);
        let asked = asked.await.unwrap();
        assert_eq!(asked[0], json!({ "camera": "yard", "right": true }));
    }

    #[tokio::test]
    async fn another_program_marks_a_moment_and_nothing_else() {
        let yard = "[[camera]]\nname='yard'\nmain='rtsp://10.9.8.7/y'";
        let f = Fixture::new(&format!("{}\n{yard}", with_user()));
        let cookie = f.app.logins.open("eva").unwrap();
        let eva = ("cookie", cookie.split(';').next().unwrap());
        let ask = async |who: (&str, &str), method: &str, uri: &str, body: serde_json::Value| {
            let headers = [("content-type", "application/json"), who];
            let a = f.send(method, uri, &headers, &body.to_string()).await;
            let body = serde_json::from_str(&a.body).unwrap_or(json!(a.body));
            (a.status.as_u16(), body)
        };
        let keys = "/api/settings/keys";
        let make = async |wanted: serde_json::Value| {
            let (status, made) = ask(eva, "POST", keys, wanted).await;
            assert_eq!(status, 200, "{made}");
            format!("Bearer {}", made["key"].as_str().unwrap())
        };
        let bell = make(json!({ "name": " Front  door ", "cameras": ["cam"] })).await;
        let reader = make(json!({ "name": "Grafana", "reads": true })).await;
        for wrong in [
            json!({ "name": "front DOOR" }),
            json!({ "name": "" }),
            json!({ "name": "x", "cameras": [] }),
            json!({ "name": "x", "cameras": ["none"] }),
        ] {
            assert_eq!(
                ask(eva, "POST", keys, wrong.clone()).await.0,
                400,
                "{wrong}"
            );
        }
        let bell = ("authorization", bell.as_str());
        let reader = ("authorization", reader.as_str());

        // Before the first one there is no database.
        let marks = "/api/bookmarks";
        let none = json!({ "bookmarks": [], "more": false });
        assert_eq!(ask(eva, "GET", marks, json!(null)).await, (200, none));
        assert_eq!(
            ask(eva, "DELETE", "/api/bookmarks/1", json!(null)).await.0,
            404
        );

        let ring = json!({ "camera": "cam", "text": "Doorbell" });
        let (status, first) = ask(bell, "POST", marks, ring.clone()).await;
        assert_eq!((status, &first["source"]), (200, &json!("Front door")));
        assert_eq!(first["start_ms"], first["end_ms"]);
        assert!((first["start_ms"].as_i64().unwrap() - now_ms()).abs() < 60_000);
        let again = ask(bell, "POST", marks, ring.clone()).await.1;
        assert_eq!(again["id"], first["id"]);
        // Phones are told about it once.
        let waiting = f.app.notices.new_marks();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].text, "Doorbell");
        let past = json!({ "camera": "cam", "start_ms": T0, "seconds": 2.5 });
        let (_, past) = ask(eva, "POST", marks, past).await;
        assert_eq!(past["source"], "eva");
        assert!(f.app.notices.new_marks().is_empty());
        assert_eq!(past["end_ms"].as_i64(), Some(T0 + 2500));
        for (wrong, status) in [
            (json!({ "camera": "yard" }), 404),
            (json!({ "camera": "none" }), 404),
            (json!({ "camera": "cam", "seconds": -1 }), 400),
            (json!({ "camera": "cam", "seconds": 90_000 }), 400),
            (json!({ "camera": "cam", "start_ms": -5 }), 400),
            (
                json!({ "camera": "cam", "start_ms": now_ms() + 600_000 }),
                400,
            ),
            (json!({ "camera": "cam", "text": "x".repeat(201) }), 400),
            (json!({ "camera": "cam", "txt": "x" }), 422),
        ] {
            assert_eq!(
                ask(bell, "POST", marks, wrong.clone()).await.0,
                status,
                "{wrong}"
            );
        }

        // One that only marks cannot even read what it has marked.
        for uri in [marks, "/api/cameras", "/api/events", keys, "/api/settings"] {
            assert_eq!(ask(bell, "GET", uri, json!(null)).await.0, 403, "{uri}");
        }
        assert_eq!(ask(bell, "GET", "/metrics", json!(null)).await.0, 401);
        // One that reads does not change anything, nor does it see other keys.
        for uri in [marks, "/api/cameras", "/api/system?minutes=60", "/metrics"] {
            assert_eq!(ask(reader, "GET", uri, json!(null)).await.0, 200, "{uri}");
        }
        for (method, uri) in [
            ("GET", keys),
            ("GET", "/api/settings"),
            ("POST", keys),
            ("DELETE", "/api/bookmarks/1"),
            ("PUT", "/api/mode"),
            ("PUT", "/api/seen"),
            ("POST", "/api/exports"),
        ] {
            assert_eq!(
                ask(reader, method, uri, ring.clone()).await.0,
                403,
                "{method} {uri}"
            );
        }

        // The login beside a key does not help it.
        let both = [eva, bell];
        assert_eq!(f.send("GET", "/api/settings", &both, "").await.status, 403);
        // What a proxy adds is not ours and changes nothing.
        let proxy = [eva, ("authorization", "Bearer eyJhbGciOi")];
        assert_eq!(f.send("GET", "/api/cameras", &proxy, "").await.status, 200);

        let (_, shown) = ask(eva, "GET", keys, json!(null)).await;
        assert_eq!(shown["keys"][0]["name"], "Front door");
        assert!(shown["keys"][0]["used_ms"].is_i64());
        // Neither the answer nor the file lets anybody in.
        let file = std::fs::read_to_string(f.dir.path().join("keys.json")).unwrap();
        for text in [shown.to_string(), file] {
            assert!(
                !text.contains(bell.1.trim_start_matches("Bearer ")),
                "{text}"
            );
        }

        let list = ask(eva, "GET", "/api/bookmarks?camera=cam", json!(null))
            .await
            .1;
        assert_eq!(list["bookmarks"].as_array().unwrap().len(), 2);
        let uri = format!("/api/bookmarks/{}", first["id"]);
        assert_eq!(ask(eva, "DELETE", &uri, json!(null)).await.0, 200);
        assert_eq!(ask(eva, "DELETE", &uri, json!(null)).await.0, 404);

        // Keys outlast a restart, and one that was removed counts no more.
        let again = keys::Keys::new(f.dir.path().join("keys.json"));
        let sent = |who: (&str, &str)| {
            let mut headers = HeaderMap::new();
            headers.insert(header::AUTHORIZATION, who.1.parse().unwrap());
            headers
        };
        assert!(matches!(again.of(&sent(reader)), Sent::Known(_)));
        let uri = "/api/settings/keys/Front%20door";
        assert_eq!(ask(eva, "DELETE", uri, json!(null)).await.0, 200);
        assert_eq!(ask(eva, "DELETE", uri, json!(null)).await.0, 404);
        assert_eq!(ask(bell, "POST", marks, ring).await.0, 401);
        assert_eq!(ask(bell, "GET", "/api/cameras", json!(null)).await.0, 401);
    }

    #[tokio::test]
    async fn a_passkey_opens_instead_of_the_password() {
        let hash = hash_password("pw").unwrap();
        let person = |name: &str, more: &str| {
            format!("[[api.user]]\nname='{name}'\npassword_hash='{hash}'\n{more}\n")
        };
        let ben = person("ben", "role='viewer'\ncameras=['cam']");
        let f = Fixture::new(&(person("eva", "") + &ben));
        let json_type = ("content-type", "application/json");
        let login = "/api/login/passkey";
        let cookie_of = |a: &Answer| {
            let cookie = a.headers[header::SET_COOKIE].to_str().unwrap();
            cookie.split(';').next().unwrap().to_owned()
        };
        let password = async |name: &str| {
            let given = json!({ "name": name, "password": "pw" }).to_string();
            cookie_of(&f.send("POST", "/api/login", &[json_type], given).await)
        };
        let ask = async |cookie: &str, method: &str, uri: &str, body: serde_json::Value| {
            let headers = [("cookie", cookie), json_type];
            let a = f.send(method, uri, &headers, body.to_string()).await;
            let value = serde_json::from_str(&a.body).unwrap_or(json!(null));
            (a.status.as_u16(), value)
        };
        let any = async || {
            let session = f.get("/api/session").await.body;
            serde_json::from_str::<serde_json::Value>(&session).unwrap()["passkeys"] == true
        };
        let open = async |device: &passkey::tests::Device| {
            let question = f.get(login).await;
            assert_eq!(question.headers["cache-control"], "no-store");
            let question: serde_json::Value = serde_json::from_str(&question.body).unwrap();
            let answer = device.sign(question["challenge"].as_str().unwrap());
            f.send("POST", login, &[json_type], answer.to_string())
                .await
        };
        let (eva, ben) = (password("eva").await, password("ben").await);
        assert_eq!(f.get("/api/passkeys").await.status, 401);
        assert!(!any().await);

        // Who may only watch has a phone as well.
        let mut phone = passkey::tests::Device::new(-7);
        (phone.origin, phone.host) = ("http://localhost:8080".into(), "localhost".into());
        let (new, all_mine) = ("/api/passkeys/new", "/api/passkeys");
        let right = json!({ "password": "pw" });
        // Who finds an open page must not make a way in that stays.
        let wrong = json!({ "password": "wrong" });
        assert_eq!(ask(&ben, "POST", new, wrong).await.0, 400);
        let (status, offer) = ask(&ben, "POST", new, right.clone()).await;
        assert_eq!((status, &offer["user"]["name"]), (200, &json!("ben")));
        let question = offer["challenge"].as_str().unwrap();
        // It was offered to somebody else.
        let (status, _) = ask(&eva, "POST", all_mine, phone.make(question)).await;
        assert_eq!(status, 400);
        assert_eq!(open(&phone).await.status, 401);
        let (status, list) = ask(&ben, "POST", all_mine, phone.make(question)).await;
        assert_eq!(
            (status, &list["passkeys"][0]["name"]),
            (200, &json!("My phone")),
            "{list}"
        );
        assert!(list.get("users").is_none() && list.get("values").is_none());
        assert!(any().await);
        // The recorder reads the settings, so they stay as they are.
        assert!(!f.dir.path().join("settings.toml").exists());
        let again = || {
            let users = f.app.config().api.user.clone();
            passkey::Passkeys::new(f.dir.path().join("passkeys.json"), &users)
        };
        assert_eq!((again().of("eva").len(), again().of("ben").len()), (0, 1));

        let by_phone = open(&phone).await;
        assert_eq!(by_phone.status, 204);
        let by_phone = cookie_of(&by_phone);
        let (_, session) = ask(&by_phone, "GET", "/api/session", json!(null)).await;
        assert_eq!(
            (&session["user"], &session["watches"]),
            (&json!("ben"), &json!(true))
        );
        // The same person as with the password, and nobody else's are to be seen.
        let status = async |cookie: &str, uri: &str| ask(cookie, "GET", uri, json!(null)).await.0;
        assert_eq!(status(&by_phone, "/api/settings").await, 403);
        let (_, evas) = ask(&eva, "GET", "/api/passkeys", json!(null)).await;
        assert_eq!(evas["passkeys"], json!([]));
        let id = list["passkeys"][0]["id"].as_str().unwrap();
        let mine = format!("/api/passkeys/{id}");
        assert_eq!(ask(&eva, "DELETE", &mine, json!(null)).await.0, 404);

        // The program was started again while somebody looked for the finger.
        let before = passkey::Challenges::new().unwrap();
        let late = phone.sign(&before.ask(passkey::LOGIN, now_ms()).unwrap());
        let late = f.send("POST", login, &[json_type], late.to_string()).await;
        assert_eq!(late.status, 409);

        // A second one of the same person is not the first.
        phone.id = vec![8; 20];
        assert_eq!(open(&phone).await.status, 401);
        phone.id = vec![7; 20];
        // The login ends with the passkey, that of the password stays.
        assert_eq!(ask(&ben, "DELETE", &mine, json!(null)).await.0, 200);
        assert_eq!(status(&by_phone, "/api/cameras").await, 401);
        assert_eq!(status(&ben, "/api/cameras").await, 200);
        assert_eq!(open(&phone).await.status, 401);

        // Somebody else helps when the phone is lost.
        let (_, offer) = ask(&ben, "POST", new, right).await;
        let made = phone.make(offer["challenge"].as_str().unwrap());
        assert_eq!(ask(&ben, "POST", all_mine, made).await.0, 200);
        let by_phone = cookie_of(&open(&phone).await);
        let all = "/api/settings/users/ben/passkeys";
        assert_eq!(ask(&ben, "DELETE", all, json!(null)).await.0, 403);
        let (code, general) = ask(&eva, "DELETE", all, json!(null)).await;
        assert_eq!((code, &general["users"][1]["passkeys"]), (200, &json!(0)));
        assert_eq!(status(&by_phone, "/api/cameras").await, 401);
        assert!(!any().await);

        // The password was changed after the question, and the person is replaced.
        let right = json!({ "password": "pw" });
        let (_, offer) = ask(&ben, "POST", new, right).await;
        let made = phone.make(offer["challenge"].as_str().unwrap());
        let users = |change: fn(&mut config::User)| {
            let mut users = f.app.config().api.user.clone();
            change(&mut users[1]);
            f.app.logins.set_users(users, Some(&cookie_header(&ben)));
        };
        users(|u| u.password_hash = config::Secret::new(hash_password("new").unwrap()));
        assert_eq!(ask(&ben, "POST", all_mine, made).await.0, 400);
        users(|_| {});
        let ben = password("ben").await;
        let right = json!({ "password": "pw" });
        let (_, offer) = ask(&ben, "POST", new, right).await;
        let made = phone.make(offer["challenge"].as_str().unwrap());
        assert_eq!(ask(&ben, "POST", all_mine, made).await.0, 200);
        assert_eq!(again().of("ben").len(), 1);
        users(|u| u.name = "another".into());
        users(|_| {});
        assert!(again().of("ben").is_empty() && !any().await);
    }

    fn cookie_header(cookie: &str) -> HeaderMap {
        HeaderMap::from_iter([(header::COOKIE, cookie.parse().unwrap())])
    }

    #[tokio::test]
    async fn a_program_switches_between_home_and_away_if_it_may() {
        let hash = hash_password("pw").unwrap();
        let f = Fixture::new(&format!(
            "[[api.user]]\nname='eva'\npassword_hash='{hash}'\n\
             [[api.user]]\nname='ben'\npassword_hash='{hash}'\nrole='viewer'\ncameras=['cam']"
        ));
        let json_type = ("content-type", "application/json");
        let log_in = async |name: &str| {
            let body = json!({ "name": name, "password": "pw" }).to_string();
            let answer = f.send("POST", "/api/login", &[json_type], &body).await;
            answer.headers[header::SET_COOKIE.as_str()]
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        };
        let (eva, ben) = (log_in("eva").await, log_in("ben").await);
        let (eva, ben) = (("cookie", eva.as_str()), ("cookie", ben.as_str()));
        let ask = async |who: (&str, &str), method: &str, uri: &str, body: serde_json::Value| {
            let headers = [who, json_type];
            let a = f.send(method, uri, &headers, &body.to_string()).await;
            let value = serde_json::from_str(&a.body).unwrap_or(json!(null));
            (a.status.as_u16(), value)
        };
        let key = async |wanted: serde_json::Value| {
            let (status, made) = ask(eva, "POST", "/api/settings/keys", wanted).await;
            assert_eq!(status, 200, "{made}");
            format!("Bearer {}", made["key"].as_str().unwrap())
        };
        let alarm = key(json!({ "name": "Alarm", "switches": true, "cameras": ["cam"] })).await;
        let reader = key(json!({ "name": "Reader", "reads": true })).await;
        let some = key(json!({ "name": "Some", "reads": true, "cameras": ["cam"] })).await;
        let [alarm, reader, some] = [&alarm, &reader, &some].map(|k| ("authorization", k.as_str()));
        let mode = "/api/mode";

        // Nothing depends on it yet, but whoever switches wants to see that it worked.
        let (status, now) = ask(alarm, "PUT", mode, json!({ "away": true })).await;
        assert_eq!((status, &now["away"]), (200, &json!(true)), "{now}");
        let since = now["since_ms"].clone();
        let again = ask(alarm, "PUT", mode, json!({ "away": true })).await.1;
        assert_eq!(again["since_ms"], since);
        for who in [alarm, reader, eva] {
            let (status, now) = ask(who, "GET", mode, json!(null)).await;
            assert_eq!((status, &now["away"]), (200, &json!(true)));
        }
        for who in [some, ben] {
            assert_eq!(ask(who, "GET", mode, json!(null)).await.0, 403);
        }
        for who in [reader, some, ben] {
            let home = json!({ "away": false });
            assert_eq!(ask(who, "PUT", mode, home).await.0, 403);
        }
        // It neither silences messages nor does anything else.
        for wrong in [
            json!({ "quiet_until_ms": now_ms() + 60_000 }),
            json!({ "away": false, "quiet_until_ms": 0 }),
        ] {
            assert_eq!(ask(alarm, "PUT", mode, wrong).await.0, 403);
        }
        for (method, uri) in [
            ("GET", "/api/cameras"),
            ("PUT", "/api/seen"),
            ("GET", "/api/settings/home"),
        ] {
            assert_eq!(ask(alarm, method, uri, json!({})).await.0, 403, "{uri}");
        }
        assert!(f.app.mode.now().away);
        assert_eq!(
            ask(alarm, "PUT", mode, json!({ "away": false })).await.0,
            200
        );
        assert!(!f.app.mode.now().away);

        // Keys that were made before this was possible still count, and cannot do it.
        let file = f.dir.path().join("keys.json");
        let text = std::fs::read_to_string(&file).unwrap();
        let old = text
            .replace("\"switches\":true,", "")
            .replace("\"switches\":false,", "");
        assert!(!old.contains("switches"));
        std::fs::write(&file, old).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, alarm.1.parse().unwrap());
        let Sent::Known(key) = keys::Keys::new(file).of(&headers) else {
            panic!("the key is lost");
        };
        assert!(key.may(&Method::POST, "/api/bookmarks") && !key.may(&Method::PUT, mode));
    }

    fn described_interface() -> String {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/api.md");
        std::fs::read_to_string(file).unwrap()
    }

    #[test]
    fn the_description_of_the_interface_names_every_address() {
        let same = |path: &str| {
            let path = path.split('?').next().unwrap_or_default();
            path.replace("{camera}", "NAME")
                .replace("{file}", "FILE")
                .replace("{token}", "TOKEN")
                .replace("{id}", "ID")
        };
        let source = include_str!("lib.rs");
        let source = source.split("#[cfg(test)]").next().unwrap();
        let routes = source.split(".route(").skip(1);
        let real: std::collections::BTreeSet<_> = routes
            .filter(|route| route.contains("get("))
            .map(|route| same(route.split('"').nth(1).unwrap()))
            // No key may read the settings, and the others are for browsers.
            .filter(|path| !path.starts_with("/api/settings/") && !path.contains("{*"))
            .filter(|path| path != "/manifest.webmanifest")
            .collect();
        assert!(real.len() > 20, "{real:?}");
        let text = described_interface();
        let told: std::collections::BTreeSet<_> = text
            .split(|c: char| c.is_whitespace() || "`(),\"".contains(c))
            .filter(|word| word.starts_with("/api/") || *word == "/metrics")
            .map(same)
            .collect();
        assert_eq!(told, real);
    }

    /// Everything that is shown has to be there and of the same kind.
    fn is_like(shown: &serde_json::Value, real: &serde_json::Value, place: &str) {
        use serde_json::Value::{Array, Null, Object};
        match (shown, real) {
            (Object(shown), Object(real)) => {
                for (key, value) in shown {
                    let there = real.get(key);
                    let there = there.unwrap_or_else(|| panic!("{place} has no {key}: {real:?}"));
                    is_like(value, there, &format!("{place}.{key}"));
                }
            }
            (Array(shown), Array(real)) => {
                // Lists of words may be empty.
                for shown in shown.iter().filter(|s| s.is_object() || s.is_array()) {
                    let first = real.first();
                    let first = first.unwrap_or_else(|| panic!("{place} is empty"));
                    is_like(shown, first, place);
                }
            }
            (Null, _) | (_, Null) => {}
            (shown, real) => {
                let same = std::mem::discriminant(shown) == std::mem::discriminant(real);
                assert!(same, "{place}: {shown} but {real}");
            }
        }
    }

    #[tokio::test]
    async fn answers_are_as_described() {
        let more = "[detect]\nobjects=['person']\n[[api.user]]\nname='eva'\npassword_hash=";
        let hash = hash_password("pw").unwrap();
        let f = Fixture::build("exports='{root}/exports'", &format!("{more}'{hash}'"));
        add_events(&f);
        let mut db = Events::open(&f.dir.path().join("events.db")).unwrap();
        let (text, confirmed) = ("A man.".into(), true);
        let description = events::Description { text, confirmed };
        db.described(3, Some(&description), None).unwrap();
        let mut places = events::Places::default();
        let (x, y, w, h) = (0.0, 0.0, 1.0, 1.0);
        places.add(&events::Area { x, y, w, h });
        let (camera, time_ms) = ("cam".to_owned(), T0);
        let moved = events::Movement {
            camera,
            time_ms,
            places,
        };
        db.apply(&[events::Change::Movement(moved)]).unwrap();
        let mut people = events::People::open(&f.app.config().storage.known_db()).unwrap();
        people.add("Eva", false).unwrap().unwrap();
        people.name_plate("1AB2345", "Eva's car").unwrap();
        let kept = json!({ "camera": "cam", "title": "Gate", "start_ms": T0, "end_ms": T0 + 1 });
        let exports = f.dir.path().join("exports");
        std::fs::write(exports.join("one.json"), kept.to_string()).unwrap();
        std::fs::write(exports.join("one.mp4"), "video").unwrap();
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        // Something that did not arrive.
        let broken = Segment {
            camera: "cam".into(),
            start_ms: T0 + 10_000,
            duration_ms: 10_000,
            media_duration: 900_000,
            bytes: 1000,
            init_len: 100,
            key: true,
            done: true,
            lost_packets: 1,
            ..Segment::default()
        };
        index.save([&broken]).unwrap();

        let cookie = f.app.logins.open("eva").unwrap();
        let cookie = [
            ("content-type", "application/json"),
            ("cookie", cookie.split(';').next().unwrap()),
        ];
        let wanted = json!({ "name": "wall", "reads": true }).to_string();
        let made = f.send("POST", "/api/settings/keys", &cookie, &wanted).await;
        let made: serde_json::Value = serde_json::from_str(&made.body).unwrap();
        let key = format!("Bearer {}", made["key"].as_str().unwrap());
        let key = [
            ("content-type", "application/json"),
            ("authorization", &key),
        ];
        let mark = json!({ "camera": "cam", "text": "Bell" }).to_string();
        f.send("POST", "/api/bookmarks", &key, mark).await;

        let mut compared = 0;
        for part in described_interface().split("\n### `GET ").skip(1) {
            let (path, rest) = part.split_once('`').unwrap();
            let Some(shown) = rest.split("```json\n").nth(1) else {
                continue;
            };
            let shown = shown.split("\n```").next().unwrap();
            let shown = serde_json::from_str(shown).unwrap_or_else(|e| panic!("{path}: {e}"));
            let real = [
                ("NAME", "cam"),
                ("ID", "3"),
                ("from=…", &format!("from={T0}")),
                ("to=…", &format!("to={}", T0 + 60_000)),
                ("step=…", "step=1000"),
                ("=…", "=0.5"),
            ];
            let uri = real
                .iter()
                .fold(path.to_owned(), |p, r| p.replace(r.0, r.1));
            // Only with more than one page there is a next one.
            let uri = if uri == "/api/events" {
                "/api/events?limit=1".into()
            } else {
                uri
            };
            let answer = f.send("GET", &uri, &key, "").await;
            assert_eq!(answer.status, StatusCode::OK, "{uri}: {}", answer.body);
            let answer = serde_json::from_str(&answer.body).unwrap();
            is_like(&shown, &answer, path);
            compared += 1;
        }
        assert_eq!(compared, 10);
        // Asking a camera where it looks logs in there, which counts if it is wrong.
        let turn = "/api/cameras/cam/turn";
        for path in ["/api/settings", "/api/settings/cameras", turn] {
            let refused = f.send("GET", path, &key, "").await.status;
            assert_eq!(refused, StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn a_link_shows_one_export_for_some_days_and_nothing_else() {
        let f = Fixture::build("exports='{root}/exports'", &with_user());
        let kept = json!({ "camera": "cam", "title": "Gate", "name": "Parcel", "start_ms": T0, "end_ms": T0 + 9000 });
        for id in ["1-cam", "2-cam"] {
            let file = |ending| f.dir.path().join(format!("exports/{id}.{ending}"));
            std::fs::write(file("json"), kept.to_string()).unwrap();
            std::fs::write(file("mp4"), format!("video {id}")).unwrap();
        }
        let given = json!({ "name": "eva", "password": "pw" }).to_string();
        let kind = ("content-type", "application/json");
        let login = f.send("POST", "/api/login", &[kind], given).await;
        let cookie = login.headers[header::SET_COOKIE].to_str().unwrap();
        let eva = [("cookie", cookie.split(';').next().unwrap()), kind];
        let link = "/api/exports/1-cam/link";
        let make = async |uri: &str, days: u32| {
            let body = json!({ "days": days }).to_string();
            f.send("POST", uri, &eva, body).await
        };
        let read = |a: &Answer| serde_json::from_str::<serde_json::Value>(&a.body).unwrap();
        for days in [0, 91] {
            assert_eq!(make(link, days).await.status, 400);
        }
        assert_eq!(make("/api/exports/3-cam/link", 1).await.status, 404);
        let made = make(link, 7).await;
        assert_eq!(made.status, 200, "{}", made.body);
        let token = read(&made)["token"].as_str().unwrap().to_owned();
        let shared = format!("/api/shared/{token}");

        // Without a login.
        let told = f.get(&shared).await;
        assert_eq!(told.status, 200);
        let told = read(&told);
        assert_eq!(
            (&told["name"], &told["bytes"]),
            (&json!("Parcel"), &json!(11))
        );
        assert_eq!((&told["id"], &told["camera"]), (&json!(null), &json!(null)));
        assert_eq!(
            f.get(&format!("{shared}/video.mp4")).await.body,
            "video 1-cam"
        );
        for closed in [
            "/api/exports",
            "/api/exports/1-cam/video.mp4",
            "/api/shared/../exports",
            "/api/shared/x",
        ] {
            assert_ne!(f.get(closed).await.status, 200, "{closed}");
        }
        assert_eq!(f.send("DELETE", link, &[], "").await.status, 401);

        // It also works for somebody who has a login, but for other cameras. Only
        // people who may change things make links.
        let some = json!({ "password": "long enough", "role": "viewer", "cameras": [] });
        let ben = "/api/settings/users/ben";
        let made = f.send("PUT", ben, &eva, some.to_string()).await;
        assert_eq!(made.status, 200, "{}", made.body);
        let cookie = f.app.logins.open("ben").unwrap();
        let ben = [("cookie", cookie.split(';').next().unwrap()), kind];
        assert_eq!(
            f.send("GET", "/api/exports/1-cam/video.mp4", &ben, "")
                .await
                .status,
            404
        );
        for uri in [shared.clone(), format!("{shared}/video.mp4")] {
            assert_eq!(f.send("GET", &uri, &ben, "").await.status, 200, "{uri}");
        }
        for method in ["POST", "DELETE"] {
            let body = json!({ "days": 1 }).to_string();
            assert_eq!(f.send(method, link, &ben, body).await.status, 403);
        }

        // The link is not kept where somebody could read it later.
        let list = f.send("GET", "/api/exports", &eva, "").await;
        assert!(!list.body.contains(&token));
        let file = std::fs::read_to_string(f.dir.path().join("links.json")).unwrap();
        assert!(!file.contains(&token));
        let until: Vec<_> = read(&list)["exports"].as_array().unwrap().clone();
        let until = until.iter().filter(|e| e["link_until_ms"].is_i64()).count();
        assert_eq!(until, 1);

        // It outlasts a start, and is over once its time has come.
        let again = links::Links::new(f.dir.path().join("links.json"));
        assert!(again.until("1-cam").is_some() && again.export(&token).is_some());
        let mut old: serde_json::Value = serde_json::from_str(&file).unwrap();
        old[0]["until_ms"] = json!(now_ms() - 1);
        std::fs::write(f.dir.path().join("old.json"), old.to_string()).unwrap();
        let old = links::Links::new(f.dir.path().join("old.json"));
        assert_eq!((old.until("1-cam"), old.export(&token)), (None, None));

        // A new one ends the one before, and it can be ended.
        let second = read(&make(link, 1).await)["token"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(f.get(&shared).await.status, 404);
        let shared = format!("/api/shared/{second}");
        assert_eq!(f.get(&shared).await.status, 200);
        assert_eq!(f.send("DELETE", link, &eva, "").await.status, 204);
        for uri in [shared.clone(), format!("{shared}/video.mp4")] {
            assert_eq!(f.get(&uri).await.status, 404);
        }
        // With the export goes its link.
        make(link, 1).await;
        let gone = f.send("DELETE", "/api/exports/1-cam", &eva, "").await;
        assert_eq!(gone.status, 204);
        assert_eq!(f.app.links.until("1-cam"), None);
    }

    #[tokio::test]
    async fn a_login_can_need_a_code_from_the_phone() {
        use base64::Engine;
        let f = Fixture::new(&with_user());
        let kind = ("content-type", "application/json");
        let uri = "/api/settings/users/eva/code";
        let log_in = async |code: Option<&str>, password: &str| {
            let given = json!({ "name": "eva", "password": password, "code": code });
            f.send("POST", "/api/login", &[kind], given.to_string())
                .await
        };
        let cookie = |a: &Answer| {
            let cookie = a.headers[header::SET_COOKIE].to_str().unwrap();
            cookie.split(';').next().unwrap().to_owned()
        };
        let (here, other) = (log_in(None, "pw").await, log_in(None, "pw").await);
        assert_eq!(
            (here.status, other.status),
            (204.try_into().unwrap(), here.status)
        );
        let (here, other) = (cookie(&here), cookie(&other));
        let eva = [("cookie", here.as_str()), kind];
        assert_eq!(f.get(uri).await.status, 401);
        let offer = f.send("GET", uri, &eva, "").await;
        assert_eq!(offer.headers["cache-control"], "no-store");
        let offer: serde_json::Value = serde_json::from_str(&offer.body).unwrap();
        let key = offer["key"].as_str().unwrap();
        // Nothing has changed before a code has fitted.
        let wrong = json!({ "key": key, "code": "12345" }).to_string();
        assert_eq!(f.send("PUT", uri, &eva, wrong).await.status, 400);
        assert_eq!(log_in(None, "pw").await.status, 204);

        let secret = config::Secret::new(key);
        let now = |ahead: i64| code::code_at(&secret, now_ms() + ahead).unwrap();
        let right = json!({ "key": key, "code": now(0) }).to_string();
        let nobody = f.send("PUT", "/api/settings/users/x/code", &eva, right.clone());
        assert_eq!(nobody.await.status, 400);
        let set = f.send("PUT", uri, &eva, right).await;
        assert_eq!(set.status, 200, "{}", set.body);
        assert!(set.body.contains("\"code\":true") && !set.body.contains(key));
        // Logged out everywhere but here, as with a new password.
        let still = |cookie: String| {
            let f = &f;
            async move {
                let sent = [("cookie", cookie.as_str())];
                f.send("GET", "/api/cameras", &sent, "").await.status
            }
        };
        assert_eq!(still(here.clone()).await, 200);
        assert_eq!(still(other).await, 401);

        let asked = log_in(None, "pw").await;
        assert_eq!(asked.status, 428);
        assert!(!asked.headers.contains_key(header::SET_COOKIE));
        // Who does not know the password does not learn that there is a code.
        assert_eq!(log_in(None, "no").await.status, 401);
        assert_eq!(log_in(Some(&now(0)), "no").await.status, 401);
        assert_eq!(log_in(Some("12345"), "pw").await.status, 401);
        assert!(f.app.halfway().is_empty());
        let code = now(0);
        let opened = log_in(Some(&code), "pw").await;
        assert_eq!(opened.status, 204);
        assert_eq!(still(cookie(&opened)).await, 200);
        assert_eq!(log_in(Some(&code), "pw").await.status, 401);
        // Nor does the password alone open the numbers for other programs.
        let basic = format!(
            "Basic {}",
            base64::prelude::BASE64_STANDARD.encode("eva:pw")
        );
        let sent = [("authorization", basic.as_str())];
        assert_eq!(f.send("GET", "/metrics", &sent, "").await.status, 401);

        // A new password leaves it on. Somebody can switch it off for a lost phone.
        let new = json!({ "password": "long enough" }).to_string();
        let user = "/api/settings/users/eva";
        assert_eq!(f.send("PUT", user, &eva, new).await.status, 200);
        assert_eq!(log_in(None, "long enough").await.status, 428);
        assert_eq!(f.send("DELETE", uri, &eva, "").await.status, 200);
        assert_eq!(log_in(None, "long enough").await.status, 204);
        assert_eq!(f.send("GET", "/metrics", &sent, "").await.status, 401);
    }

    /// What was done, as soon as there are so many entries.
    async fn noted(f: &Fixture, count: usize) -> Vec<serde_json::Value> {
        let path = f.app.config().storage.log_db();
        for _ in 0..100 {
            let all = events::Log::open_read_only(&path).and_then(|db| db.list(&[], None, 100));
            let all = all.unwrap_or_default();
            if all.len() >= count {
                let shown = |e: &events::Entry| {
                    json!([e.who, e.kind.name(), e.what, e.about, e.cameras, e.from_ms])
                };
                return all.iter().rev().map(shown).collect();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("fewer than {count} entries");
    }

    #[tokio::test]
    async fn nothing_is_lost_when_the_log_is_damaged() {
        let f = Fixture::new(&with_user());
        let path = f.app.config().storage.log_db();
        std::fs::write(&path, "no database ".repeat(1000)).unwrap();
        let app = f.app.clone();
        std::thread::spawn(move || log::run(&app));
        let given = json!({ "name": "eva", "password": "pw" }).to_string();
        let kind = [("content-type", "application/json")];
        let login = f.send("POST", "/api/login", &kind, given).await;
        assert_eq!(login.status, 204);
        let entry = json!(["eva", "login", "", "", [], null]);
        assert_eq!(noted(&f, 1).await, [entry]);
        let db = events::Log::open_read_only(&path).unwrap();
        assert_eq!(db.list(&[], None, 9).unwrap()[0].times, 1);
    }

    #[tokio::test]
    async fn watching_is_not_taken_for_a_download() {
        let f = with_exports();
        let app = f.app.clone();
        std::thread::spawn(move || log::run(&app));
        let kept = json!({ "camera": "cam", "title": "Gate", "start_ms": T0, "end_ms": T0 + 9000 });
        let file = |name: &str| f.dir.path().join("exports").join(name);
        std::fs::write(file("1-cam.json"), kept.to_string()).unwrap();
        std::fs::write(file("1-cam.mp4"), "video").unwrap();
        let (from, to) = (T0 + 2000, T0 + 3500);
        let clip = format!("/api/cameras/cam/clip.mp4?from={from}&to={to}");
        let export = "/api/exports/1-cam/video.mp4";
        // Made up numbers do not make a line each.
        for uri in [
            format!("{clip}&play=1"),
            clip.clone(),
            export.to_owned(),
            format!("{export}?from=1"),
            format!("{export}?from=2"),
            format!("{export}?download=1&from=3"),
            format!("{export}?download=1&from=4"),
        ] {
            assert_eq!(f.get(&uri).await.status, 200, "{uri}");
        }
        // Only a look at what could be taken over, and pauses.
        let kind = [("content-type", "application/json")];
        let look = json!({ "text": "cameras:\n  a:\n    ffmpeg:\n      inputs:\n        - path: rtsp://10.0.0.1/a\n          roles: [record]\n" })
            .to_string();
        let look = f.send("POST", "/api/settings/frigate", &kind, look).await;
        assert_eq!(look.status, 200, "{}", look.body);
        for mode in [
            json!({ "quiet_until_ms": now_ms() + 60_000 }),
            json!({ "quiet_until_ms": 0 }),
            json!({ "away": true }),
        ] {
            let answer = f.send("PUT", "/api/mode", &kind, mode.to_string()).await;
            assert_eq!(answer.status, 200, "{}", answer.body);
        }
        assert_eq!(
            noted(&f, 7).await,
            [
                json!([null, "watched", "", "", ["cam"], null]),
                json!([null, "saved", "", "", ["cam"], from]),
                json!([null, "watched", "export", "", ["cam"], null]),
                json!([null, "saved", "export", "", ["cam"], null]),
                json!([null, "changed", "PUT mode", "paused", [], null]),
                json!([null, "changed", "PUT mode", "resumed", [], null]),
                json!([null, "changed", "PUT mode", "away", [], null]),
            ]
        );
    }

    #[tokio::test]
    async fn a_right_password_without_a_code_is_noted() {
        use base64::Engine;
        let key = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
        let f = Fixture::new(&format!("{}\ncode_key='{key}'", with_user()));
        let app = f.app.clone();
        std::thread::spawn(move || log::run(&app));
        let kind = [("content-type", "application/json")];
        let log_in = async |code: Option<String>| {
            let given = json!({ "name": "eva", "password": "pw", "code": code }).to_string();
            f.send("POST", "/api/login", &kind, given).await.status
        };
        let begun = || {
            let all = f.app.halfway();
            all.iter().map(|(k, e)| (k.clone(), e.start_ms)).next()
        };
        // The usual way is one line.
        assert_eq!(log_in(None).await, 428);
        let (whom, first) = begun().unwrap();
        let code = code::code_at(&config::Secret::new(key), now_ms());
        assert_eq!(log_in(code).await, 204);
        give_up(&f.app, &whom, first);
        // Here nothing follows.
        assert_eq!(log_in(None).await, 428);
        let (whom, second) = begun().unwrap();
        give_up(&f.app, &whom, second);
        give_up(&f.app, &whom, second);
        for _ in 0..5 {
            assert_eq!(log_in(Some("1".into())).await, 401);
        }
        assert_eq!(log_in(Some("1".into())).await, 423);
        let basic = |password: &str| {
            let both = base64::prelude::BASE64_STANDARD.encode(format!("eva:{password}"));
            format!("Basic {both}")
        };
        for password in ["pw", "no"] {
            let (sent, asked) = (basic(password), std::time::Instant::now());
            let sent = [("authorization", sent.as_str())];
            assert_eq!(f.send("GET", "/metrics", &sent, "").await.status, 401);
            assert!(asked.elapsed() >= WRONG_COSTS, "{password}");
        }
        assert_eq!(
            noted(&f, 4).await,
            [
                json!(["eva", "login", "", "", [], null]),
                json!(["eva", "refused", "no code", "", [], null]),
                json!(["eva", "refused", "code", "", [], null]),
                json!(["eva", "refused", "", "", [], null]),
            ]
        );
    }

    /// Asks and hangs up before there is an answer.
    async fn hang_up(f: &Fixture, uri: &str, headers: &[(&str, &str)], body: String) {
        let method = if body.is_empty() { "GET" } else { "POST" };
        let asked = f.send(method, uri, headers, body);
        let early = tokio::time::timeout(Duration::from_millis(5), asked).await;
        assert!(early.is_err(), "too late for this test");
    }

    #[tokio::test]
    async fn who_hangs_up_early_is_noted_all_the_same() {
        use base64::Engine;
        let key = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
        let f = Fixture::new(&format!("{}\ncode_key='{key}'", with_user()));
        let app = f.app.clone();
        std::thread::spawn(move || log::run(&app));
        let kind = [("content-type", "application/json")];
        let given = json!({ "name": "eva", "password": "pw", "code": "1" }).to_string();
        hang_up(&f, "/api/login", &kind, given).await;
        let first = json!(["eva", "refused", "code", "", [], null]);
        assert_eq!(noted(&f, 1).await, std::slice::from_ref(&first));
        let both = base64::prelude::BASE64_STANDARD.encode("eva:pw");
        let sent = [("authorization", format!("Basic {both}"))];
        let sent = [(sent[0].0, sent[0].1.as_str())];
        hang_up(&f, "/metrics", &sent, String::new()).await;
        let second = json!(["eva", "refused", "no code", "", [], null]);
        assert_eq!(noted(&f, 2).await, [first, second]);
    }

    #[tokio::test]
    async fn no_login_is_noted_if_the_password_was_changed_meanwhile() {
        let f = Fixture::new(&with_user());
        let app = f.app.clone();
        std::thread::spawn(move || log::run(&app));
        let turn = f.app.login_queue.clone().acquire_owned().await.unwrap();
        let kind = [("content-type", "application/json")];
        let given = json!({ "name": "eva", "password": "pw" }).to_string();
        let change = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            // Also the same password counts as another one, because it is mixed anew.
            let mut users = f.app.config().api.user.clone();
            users[0].password_hash = config::Secret::new(hash_password("pw").unwrap());
            f.app.logins.set_users(users, None);
            drop(turn);
        };
        let (answer, ()) = tokio::join!(f.send("POST", "/api/login", &kind, given), change);
        assert_eq!(answer.status, 401);
        assert_eq!(
            noted(&f, 1).await,
            [json!(["eva", "refused", "", "", [], null])]
        );
    }

    #[tokio::test]
    async fn links_do_not_hold_up_the_others() {
        let f = with_exports();
        let kept = json!({ "camera": "cam", "title": "Gate", "start_ms": T0, "end_ms": T0 + 9000 });
        let file = |ending| f.dir.path().join(format!("exports/1-cam.{ending}"));
        let video: Vec<u8> = (0..300_000_u32).map(|i| b'a' + (i % 23) as u8).collect();
        std::fs::write(file("json"), kept.to_string()).unwrap();
        std::fs::write(file("mp4"), &video).unwrap();
        let token = f.app.links.for_test("1-cam", "one");
        let (own, shared) = (
            "/api/exports/1-cam/video.mp4".to_owned(),
            format!("/api/shared/{token}/video.mp4"),
        );
        let far = tokio::time::Instant::now() + Duration::from_secs(600);
        let soon = Duration::from_millis(300);
        for (held, waits, goes) in [
            (&f.app.shared_pace, &shared, &own),
            (&f.app.pace, &own, &shared),
        ] {
            held.hold(far).await;
            let answer = f.get(goes).await;
            assert_eq!(answer.body.as_bytes(), video, "{goes}");
            assert_eq!(answer.headers[header::CONTENT_LENGTH], "300000");
            let part = f
                .send("GET", goes, &[("range", "bytes=70000-199999")], "")
                .await;
            assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
            assert_eq!(part.headers[header::CONTENT_LENGTH], "130000");
            assert_eq!(part.body.as_bytes(), &video[70_000..200_000]);
            let late = tokio::time::timeout(soon, f.get(waits)).await;
            assert!(late.is_err(), "{waits}");
            held.hold(tokio::time::Instant::now()).await;
        }
        // Only so many with one link, and a place is free again when somebody leaves.
        std::fs::copy(file("json"), f.dir.path().join("exports/2-cam.json")).unwrap();
        std::fs::copy(file("mp4"), f.dir.path().join("exports/2-cam.mp4")).unwrap();
        let other = f.app.links.for_test("2-cam", "two");
        let ask = async || {
            let request = Request::builder()
                .uri(&shared)
                .header("host", "localhost:8080");
            let request = request.body(Body::empty()).unwrap();
            f.router.clone().oneshot(request).await.unwrap()
        };
        let mut unread = Vec::new();
        for _ in 0..links::MOST_WATCHING {
            unread.push(ask().await);
        }
        assert!(unread.iter().all(|a| a.status() == 200));
        assert_eq!(ask().await.status(), 503);
        let other = format!("/api/shared/{other}/video.mp4");
        assert_eq!(f.get(&other).await.status, 200);
        assert_eq!(f.get(&own).await.status, 200);
        unread.pop();
        assert_eq!(f.get(&shared).await.status, 200);
    }

    #[tokio::test]
    async fn it_is_known_who_has_done_what() {
        let hash = hash_password("pw").unwrap();
        let users = format!(
            "{}\n[[api.user]]\nname='ben'\npassword_hash='{hash}'\nrole='viewer'",
            with_user()
        );
        let f = Fixture::build("exports='{root}/exports'", &users);
        let noted = f.app.clone();
        std::thread::spawn(move || log::run(&noted));
        let kind = ("content-type", "application/json");
        let log_in = async |name: &str, password: &str| {
            let given = json!({ "name": name, "password": password }).to_string();
            f.send("POST", "/api/login", &[kind], given).await
        };
        assert_eq!(log_in("eva", "hunter2").await.status, 401);
        // Typed into the wrong field.
        assert_eq!(log_in("hunter2", "").await.status, 401);
        let cookie = |a: &Answer| {
            let all = a.headers[header::SET_COOKIE].to_str().unwrap();
            all.split(';').next().unwrap().to_owned()
        };
        let eva = cookie(&log_in("eva", "pw").await);
        let ben = cookie(&log_in("ben", "pw").await);
        let eva = [("cookie", eva.as_str()), kind];
        let ben = [("cookie", ben.as_str())];

        let playlist = format!(
            "/api/cameras/cam/playlist.m3u8?from={T0}&to={}",
            T0 + 60_000
        );
        for _ in 0..3 {
            assert_eq!(f.send("GET", &playlist, &ben, "").await.status, 200);
        }
        let patch = json!({ "password": "hunter2", "detect": { "fps": 4 } }).to_string();
        let camera = "/api/settings/cameras/cam";
        let answer = f.send("PATCH", camera, &eva, patch).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        // What did not happen is not told.
        let wrong = json!({ "nonsense": 1 }).to_string();
        assert_eq!(f.send("PATCH", camera, &eva, wrong).await.status, 400);
        let person = json!({ "name": "Petr" }).to_string();
        let made = f.send("POST", "/api/people", &eva, person).await;
        let id = serde_json::from_str::<serde_json::Value>(&made.body).unwrap()["id"].to_string();
        let uri = format!("/api/people/{id}");
        assert_eq!(f.send("DELETE", &uri, &eva, "").await.status, 204);

        let ask = async |uri: &str| f.send("GET", uri, &eva, "").await;
        let all = async |uri: &str| {
            let answer = ask(uri).await;
            assert_eq!(answer.status, 200, "{}", answer.body);
            assert!(!answer.body.contains("hunter2"), "{}", answer.body);
            serde_json::from_str::<serde_json::Value>(&answer.body).unwrap()
        };
        let mut found = json!(null);
        for _ in 0..100 {
            found = all("/api/settings/log").await;
            if found["entries"].as_array().unwrap().len() == 8 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let shown: Vec<_> = found["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| json!([e["who"], e["kind"], e["what"], e["about"], e["cameras"]]))
            .collect();
        assert_eq!(
            shown,
            [
                json!(["eva", "changed", "DELETE people/{id}", "Petr", []]),
                json!(["eva", "changed", "POST people", "Petr", []]),
                json!([
                    "eva",
                    "changed",
                    "PATCH settings/cameras/{camera}",
                    "password, detect.fps",
                    ["cam"]
                ]),
                json!(["ben", "watched", "", "", ["cam"]]),
                json!(["ben", "login", "", "", []]),
                json!(["eva", "login", "", "", []]),
                json!([null, "refused", "", "", []]),
                json!(["eva", "refused", "", "", []]),
            ]
        );
        let some = all("/api/settings/log?kinds=login,refused").await;
        assert_eq!(some["entries"].as_array().unwrap().len(), 4);
        assert_eq!(ask("/api/settings/log?kinds=x").await.status, 400);
        // Who only watches does not see what others do.
        let refused = f.send("GET", "/api/settings/log", &ben, "").await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert!(!refused.body.contains("eva"));
    }

    /// A camera whose bell rings with the second question, and who has asked it.
    fn doorbell() -> (u16, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let users = Arc::new(Mutex::new(Vec::new()));
        let known = users.clone();
        std::thread::spawn(move || {
            let mut asked = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut question = vec![0; length];
                reader.read_exact(&mut question).unwrap();
                let question = String::from_utf8(question).unwrap();
                if let Some((_, user)) = question.split_once("<Username>") {
                    let user = user.split('<').next().unwrap();
                    known.lock().unwrap().push(user.to_owned());
                }
                let body = if question.contains("<GetCapabilities ") {
                    "<C><Media><XAddr>http://x/m</XAddr></Media><Events><XAddr>http://x/e</XAddr></Events></C>".into()
                } else if question.contains("<CreatePullPointSubscription ") {
                    "<R><SubscriptionReference><Address>http://x/p</Address></SubscriptionReference></R>".into()
                } else if question.contains("<PullMessages ") {
                    asked += 1;
                    let news = |topic: &str| {
                        format!(
                            "<NotificationMessage><Topic>tns1:{topic}</Topic><Message><Message UtcTime=\"x\"><Data><SimpleItem Name=\"State\" Value=\"true\"/></Data></Message></Message></NotificationMessage>"
                        )
                    };
                    let news = match asked {
                        2 => {
                            news("VideoSource/MotionAlarm")
                                + &news("RuleEngine/MyRuleDetector/Visitor")
                        }
                        _ => String::new(),
                    };
                    format!("<PullMessagesResponse>{news}</PullMessagesResponse>")
                } else {
                    "<R/>".to_owned()
                };
                let xml = format!("<Envelope><Body>{body}</Body></Envelope>");
                let length = xml.len();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{xml}"
                )
                .unwrap();
            }
        });
        (port, users)
    }

    #[test]
    fn a_camera_in_the_network_is_recognised_as_a_known_one() {
        let f = Fixture::new(
            "[[camera]]\nname='door'\ntitle='Door'\nmain='rtsp://eva:hunter2@10.0.0.7/x'\n\
             [[camera]]\nname='shed'\nmain='rtmp://10.0.0.8/x'\n",
        );
        let found = [7, 8, 9].map(|last| onvif::Nearby {
            host: std::net::Ipv4Addr::new(10, 0, 0, last),
            port: 80,
            name: None,
            model: Some("M".into()),
        });
        let known = settings::known(&found, &f.app.config());
        let titles: Vec<_> = known.iter().map(|k| k["title"].as_str()).collect();
        assert_eq!(titles, [Some("Door"), Some("shed"), None]);
        assert_eq!(known[2]["host"], "10.0.0.9");
        assert!(!json!(known).to_string().contains("hunter2"));
    }

    #[tokio::test]
    async fn a_camera_is_asked_with_the_login_that_is_meant() {
        let (port, users) = doorbell();
        let f = Fixture::new(
            "[[camera]]\nname='door'\nmain='rtsp://eva:hunter2@127.0.0.1/x'\n\
             onvif_username='bell'\nonvif_password='ding'\n",
        );
        for (user, onvif) in [("eva", false), ("bell", true)] {
            users.lock().unwrap().clear();
            let host = format!("127.0.0.1:{port}");
            let ask_for = json!({ "host": host, "username": user, "name": "door", "onvif": onvif });
            let (status, found) = ask(&f, "POST", "/api/settings/find", ask_for).await;
            assert_eq!(
                (status, &found["port"]),
                (200.try_into().unwrap(), &json!(port))
            );
            let users = users.lock().unwrap();
            assert!(
                !users.is_empty() && users.iter().all(|u| u == user),
                "{users:?}"
            );
        }
        // Neither password goes to another device.
        for onvif in [false, true] {
            let ask_for =
                json!({ "host": "10.6.6.6", "username": "x", "name": "door", "onvif": onvif });
            let (status, _) = ask(&f, "POST", "/api/settings/find", ask_for).await;
            assert_eq!(status, 400);
        }
    }

    #[tokio::test]
    async fn a_bell_of_a_camera_becomes_a_bookmark() {
        let (port, _) = doorbell();
        let camera = |name: &str, port: u16| {
            format!(
                "[[camera]]\nname='{name}'\nmain='rtsp://127.0.0.1/x'\n\
                 own_events=['doorbell']\nown_events_port={port}\n"
            )
        };
        let f = Fixture::new(&(camera("door", port) + &camera("dead", 1)));
        let listening = tokio::spawn(own_events::run(f.app.clone()));
        let mut list = json!(null);
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            list = serde_json::from_str(&f.get("/api/bookmarks").await.body).unwrap();
            // While the file is being made it cannot be read for a moment.
            if (list["bookmarks"].as_array()).is_some_and(|l| !l.is_empty()) {
                break;
            }
        }
        // The motion was not wanted.
        let marks = list["bookmarks"].as_array().unwrap();
        assert_eq!(marks.len(), 1, "{list}");
        assert_eq!(marks[0]["camera"], "door");
        assert_eq!(marks[0]["text"], "Doorbell");
        assert_eq!(marks[0]["source"], "the camera");
        // It is told only after it was stored.
        let mut told = 0;
        for _ in 0..100 {
            told += f.app.notices.new_marks().len();
            if told > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(told, 1);

        let all: serde_json::Value =
            serde_json::from_str(&f.get("/api/cameras").await.body).unwrap();
        let of = |name: &str| {
            let mut all = all["cameras"].as_array().unwrap().iter();
            all.find(|c| c["name"] == name).unwrap()["own_events"].clone()
        };
        assert_eq!(
            (&of("door")["on"], &of("door")["last"][0]),
            (&json!(true), &json!("doorbell"))
        );
        assert_eq!(of("dead")["on"], false);
        assert_eq!(of("dead")["error"], "the camera does not answer");
        assert_eq!(of("cam"), json!(null));
        listening.abort();
    }

    #[tokio::test]
    async fn damaged_bookmarks_do_not_stop_a_bell() {
        let f = Fixture::new("");
        let path = f.app.config().storage.bookmarks_db();
        let ring = || json!({ "camera": "cam", "text": "Bell" });
        assert_eq!(ask(&f, "POST", "/api/bookmarks", ring()).await.0, 200);
        std::fs::write(&path, vec![0x55; 8192]).unwrap();
        assert_eq!(ask(&f, "POST", "/api/bookmarks", ring()).await.0, 200);
        let list = f.get("/api/bookmarks").await.body;
        let list: serde_json::Value = serde_json::from_str(&list).unwrap();
        assert_eq!(list["bookmarks"].as_array().unwrap().len(), 1);
        // Somebody may still be able to save something from it.
        assert!(path.with_file_name("bookmarks.db.damaged").exists());
        assert!(!events::Bookmarks::is_damaged(&path));
    }

    #[tokio::test]
    async fn nobody_waits_long_for_pictures() {
        let f = Fixture::new("[[notify]]\nname='phone'\nurl='http://127.0.0.1:9/x'");
        // The analysis takes the question and never answers.
        let socket = f.app.config().storage.pictures_socket();
        let _hangs = std::os::unix::net::UnixListener::bind(socket).unwrap();
        let rule = f.app.config().notify[0].clone();
        let message = |n: i64| notify::Message {
            rule: config::Notify {
                picture: true,
                ..rule.clone()
            },
            title: "Alarm".into(),
            text: String::new(),
            link: None,
            event: None,
            scene: Some(("cam".into(), T0 + n)),
            picture: None,
            urgent: notify::Urgent::Yes,
            details: json!(null),
        };
        let begun = std::time::Instant::now();
        let within = Duration::from_millis(300);
        notices::tell_with_pictures(&f.app, (0..20).map(message).collect(), within).await;
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn bookmarks_of_hidden_cameras_are_hidden() {
        let hash = hash_password("pw").unwrap();
        let ben = format!(
            "[[api.user]]\nname='ben'\npassword_hash='{hash}'\nrole='viewer'\ncameras=['yard']"
        );
        let yard = "[[camera]]\nname='yard'\nmain='rtsp://10.9.8.7/y'";
        let f = Fixture::new(&format!("{}\n{ben}\n{yard}", with_user()));
        let path = f.app.config().storage.bookmarks_db();
        let mut db = events::Bookmarks::open(&path).unwrap();
        for camera in ["cam", "yard"] {
            let bookmark = events::Bookmark {
                camera: camera.into(),
                text: format!("at {camera}"),
                start_ms: T0,
                end_ms: T0,
                ..Default::default()
            };
            db.add(&bookmark, 0).unwrap();
        }
        let cookie = f.app.logins.open("ben").unwrap();
        let headers = [
            ("cookie", cookie.split(';').next().unwrap()),
            ("content-type", "application/json"),
        ];
        for uri in ["/api/bookmarks", "/api/bookmarks?camera=cam"] {
            let list = f.send("GET", uri, &headers, "").await.body;
            assert!(!list.contains("at cam"), "{list}");
            assert_eq!(list.contains("at yard"), !uri.contains("cam"), "{list}");
        }
        // Who only watches does not mark either.
        let body = json!({ "camera": "yard" }).to_string();
        let marked = f.send("POST", "/api/bookmarks", &headers, &body).await;
        assert_eq!(marked.status, 403);
        let removed = f.send("DELETE", "/api/bookmarks/2", &headers, "").await;
        assert_eq!(removed.status, 403);
    }

    #[tokio::test]
    async fn an_update_is_only_asked_for() {
        let f = Fixture::new("");
        let uri = "/api/settings/update";
        let (start, look) = (json!({ "start": true }), json!({}));
        let show = async || {
            let answer = f.get(uri).await;
            serde_json::from_str::<serde_json::Value>(&answer.body).unwrap()
        };
        let offered = async || {
            let answer = f.get("/api/cameras").await;
            serde_json::from_str::<serde_json::Value>(&answer.body).unwrap()["update"].clone()
        };
        // Without a helper nobody would hear it.
        assert_eq!(show().await["possible"], false);
        assert_eq!(ask(&f, "POST", uri, start.clone()).await.0, 409);
        assert!(!f.dir.path().join("update-start").exists());

        let tell = |text: &str| {
            let place = f.dir.path().join("update");
            std::fs::create_dir_all(&place).unwrap();
            std::fs::write(place.join("state"), text).unwrap();
            std::fs::write(place.join("news"), "Faster\n<b>Better</b>\n").unwrap();
        };
        tell("looked=1800000000\nnewest=abc1234\ncount=0\n");
        let shown = show().await;
        assert_eq!(
            (&shown["possible"], &shown["news"]),
            (&json!(true), &json!([]))
        );
        assert_eq!(offered().await, json!(null));
        assert_eq!(ask(&f, "POST", uri, start.clone()).await.0, 409);
        assert_eq!(ask(&f, "POST", uri, look).await.0, 200);
        assert!(f.dir.path().join("update-look").exists());

        tell("looked=1800000000\nnewest=abc1234\ncount=2\n");
        assert_eq!(offered().await, "abc1234");
        // Nobody chooses what is installed.
        let other = json!({ "start": true, "version": "0000000" });
        assert_eq!(ask(&f, "POST", uri, other).await.0, 422);
        let (status, shown) = ask(&f, "POST", uri, start.clone()).await;
        assert_eq!(
            (status, &shown["news"]),
            (200, &json!(["Faster", "<b>Better</b>"]))
        );
        assert!(shown["asked_ms"].is_i64());
        let left = std::fs::read(f.dir.path().join("update-start")).unwrap();
        assert!(left.is_empty());
        // Once is enough.
        assert_eq!(ask(&f, "POST", uri, start).await.0, 409);
    }

    #[tokio::test]
    async fn who_only_watches_changes_nothing() {
        let f = Fixture::new("");
        let user = |name: &str| format!("/api/settings/users/{name}");
        let watcher = json!({ "password": "long enough", "role": "viewer" });
        // Somebody has to be able to change things.
        let (status, alone) = ask(&f, "PUT", &user("ben"), watcher.clone()).await;
        assert!(status == 400 && alone["error"].as_str().unwrap().contains("admin"));
        let admin = json!({ "password": "long enough" });
        assert_eq!(ask(&f, "PUT", &user("eva"), admin).await.0, 200);

        let cookie = |name: &str| {
            let cookie = f.app.logins.open(name).unwrap();
            cookie.split(';').next().unwrap().to_owned()
        };
        let as_user = async |cookie: &str, method: &str, uri: &str, body: serde_json::Value| {
            let headers = [("content-type", "application/json"), ("cookie", cookie)];
            let answer = f.send(method, uri, &headers, &body.to_string()).await;
            answer.status.as_u16()
        };
        let eva = cookie("eva");
        assert_eq!(as_user(&eva, "PUT", &user("ben"), watcher).await, 200);
        let ben = cookie("ben");
        for uri in ["/api/cameras", "/api/storage", "/api/session"] {
            assert_eq!(as_user(&ben, "GET", uri, json!(null)).await, 200, "{uri}");
        }
        let seen = json!({ "until_ms": 5 });
        assert_eq!(as_user(&ben, "PUT", "/api/seen", seen).await, 200);
        // Asked, and refused only because this is no picture.
        let alike = "/api/events/alike";
        assert_eq!(as_user(&ben, "POST", alike, json!({})).await, 400);
        for (method, uri) in [
            ("GET", "/api/settings"),
            ("GET", "/api/settings/cameras"),
            ("PATCH", "/api/settings"),
            ("PUT", "/api/mode"),
            ("GET", "/api/settings/home"),
            ("GET", "/api/settings/update"),
            ("POST", "/api/settings/update"),
            ("PUT", "/api/settings/users/ben"),
            ("DELETE", "/api/settings/users/eva"),
            ("POST", "/api/settings/try"),
            ("POST", "/api/settings/find"),
            ("POST", "/api/settings/nearby"),
            ("POST", "/api/cameras/cam/turn"),
            ("POST", "/api/cameras/cam/view"),
            ("POST", "/api/exports"),
            ("DELETE", "/api/exports/x"),
            ("PATCH", "/api/exports/x"),
        ] {
            let status = as_user(&ben, method, uri, json!({})).await;
            assert_eq!(status, 403, "{method} {uri}");
        }
        // A new role counts at once and needs no new password.
        let promoted = json!({ "role": "admin" });
        assert_eq!(as_user(&eva, "PUT", &user("ben"), promoted).await, 200);
        assert_eq!(
            as_user(&ben, "GET", "/api/settings", json!(null)).await,
            200
        );
    }

    #[tokio::test]
    async fn who_sees_some_cameras_learns_nothing_of_the_others() {
        let hash = hash_password("pw").unwrap();
        let users = format!(
            "[detect]\n[recognise]\nfaces=true\n\
             [[api.user]]\nname='eva'\npassword_hash='{hash}'\n\
             [[api.user]]\nname='ben'\npassword_hash='{hash}'\nrole='viewer'\ncameras=['yard']\n\
             [[api.user]]\nname='nobody'\npassword_hash='{hash}'\nrole='viewer'\ncameras=['gone']\n\
             [[notify]]\nname='phone'\nurl='http://127.0.0.1:9/x'\n\
             [[camera]]\nname='yard'\ntitle='Yard'\nmain='rtsp://10.9.8.7/y'"
        );
        let f = Fixture::build("exports='{root}/exports'", &users);
        let mut db = Events::open(&f.app.config().storage.events_db()).unwrap();
        // The odd ones belong to the hidden camera.
        let changes = (1..=4).flat_map(|id| {
            let camera = if id % 2 == 1 { "cam" } else { "yard" };
            let event = events::Event {
                id,
                camera: camera.into(),
                object: Object::Person,
                start_ms: T0 + id * 1000,
                last_ms: T0 + id * 1000,
                end_ms: Some(T0 + id * 1000),
                score: 0.9,
                best_ms: T0,
                area: events::Area::default(),
                zones: vec![],
                speed: None,
                description: None,
                recognised: events::Recognised::default(),
            };
            [
                events::Change::Event(event),
                events::Change::Thumbnail(id, b"jpeg".to_vec()),
                events::Change::Picture(id, false, vec![1]),
            ]
        });
        db.apply(&changes.collect::<Vec<_>>()).unwrap();
        let pictures = db.pictures(9).unwrap().into_iter();
        let understood: Vec<_> = pictures.map(|p| (p, Some(vec![0.6, 0.8]))).collect();
        db.understood(&understood).unwrap();
        for (id, camera) in [("a", "cam"), ("b", "yard")] {
            let kept =
                json!({ "camera": camera, "title": camera, "start_ms": T0, "end_ms": T0 + 5 });
            let path = f.dir.path().join("exports");
            std::fs::write(path.join(format!("{id}.json")), kept.to_string()).unwrap();
            std::fs::write(path.join(format!("{id}.mp4")), "video").unwrap();
        }
        let mut people = events::People::open(&f.app.config().storage.known_db()).unwrap();
        let anna = people.add("Anna", false).unwrap().unwrap();
        people.add_picture(anna, b"\xff\xd8\xffface").unwrap();
        people.name_plate("1AB2345", "Van").unwrap();

        let get = async |name: &str, uri: &str| {
            let cookie = f.app.logins.open(name).unwrap();
            let cookie = cookie.split(';').next().unwrap();
            let a = f.send("GET", uri, &[("cookie", cookie)], "").await;
            (a.status.as_u16(), a.body)
        };
        let time = format!("from={T0}&to={}", T0 + 60_000);
        let hidden = [
            format!("/api/cameras/cam/recordings?{time}"),
            format!("/api/cameras/cam/playlist.m3u8?{time}"),
            format!("/api/cameras/cam/motion?{time}&x=0&y=0&w=1&h=1"),
            format!("/api/cameras/cam/clip.mp4?{time}"),
            format!("/api/cameras/cam/glimpse.mp4?at={T0}"),
            format!("/api/cameras/cam/segments/{T0}.mp4"),
            "/api/cameras/cam/areas".into(),
            "/api/cameras/cam/turn".into(),
            "/api/cameras/cam/live".into(),
            "/api/cameras/cam/live.mp4".into(),
            "/api/cameras/c%61m/areas".into(),
            "/api/events/1".into(),
            "/api/events/%31".into(),
            "/api/events/+1".into(),
            "/api/events/1/thumbnail.jpg".into(),
            "/api/events/1/face.jpg".into(),
            "/api/events/1/plate.jpg".into(),
            "/api/events?like=1".into(),
            "/api/events?like=2&unlike=1".into(),
            "/api/events?like=2,99".into(),
            "/api/exports/a/video.mp4".into(),
            "/api/exports/a/picture".into(),
        ];
        for uri in &hidden {
            assert_eq!(get("ben", uri).await.0, 404, "{uri}");
            assert_eq!(get("nobody", uri).await.0, 404, "{uri}");
        }
        for uri in [
            "/api/storage",
            "/api/system?minutes=60",
            "/api/system/losses",
            "/api/faces/1",
            "/metrics",
            "/api/new",
        ] {
            assert_eq!(get("ben", uri).await.0, 403, "{uri}");
        }
        for uri in [
            "/api/events/2",
            "/api/events/2/thumbnail.jpg",
            "/api/exports/b/video.mp4",
        ] {
            assert_eq!(get("ben", uri).await.0, 200, "{uri}");
            assert_eq!(get("nobody", uri).await.0, 404, "{uri}");
        }
        // The computer works for all cameras, so its load tells of the hidden ones.
        let status = index::RecorderStatus {
            free_bytes: 5,
            error: Some("camera \"cam\" has no address".into()),
            ..index::RecorderStatus::default()
        };
        let mut index = Index::open(&f.app.config().storage.recorder_db()).unwrap();
        index.save_status(&status, &[]).unwrap();
        let overview = async |name: &str| {
            let body = get(name, "/api/cameras").await.1;
            serde_json::from_str::<serde_json::Value>(&body).unwrap()
        };
        let (eva, ben) = (overview("eva").await, overview("ben").await);
        assert_eq!(eva["recorder"]["free_bytes"], 5);
        assert!(eva["load"].is_object());
        assert_eq!(ben["recorder"]["free_bytes"], json!(null));
        assert_eq!(ben["load"], json!(null));
        assert_eq!(ben["analyzer"]["search_waiting"], json!(null));
        let error = ben["recorder"]["error"].as_str().unwrap();
        assert!(!error.contains("cam"), "{error}");
        // Lists contain only what may be seen, whatever is asked for.
        for (uri, list, some, all) in [
            ("/api/events", "events", 2, 4),
            ("/api/events?camera=cam", "events", 0, 2),
            ("/api/events?camera=cam,yard", "events", 2, 4),
            ("/api/events?like=2", "events", 1, 3),
            (&format!("/api/events/marks?{time}"), "marks", 0, 0),
            (&format!("/api/activity?{time}&step=60000"), "parts", 1, 2),
            ("/api/exports", "exports", 1, 2),
            ("/api/cameras", "cameras", 1, 2),
        ] {
            for (name, count) in [("ben", some), ("eva", all), ("nobody", 0)] {
                let (status, body) = get(name, uri).await;
                if (name, uri) == ("nobody", "/api/events?like=2") {
                    assert_eq!(status, 404);
                    continue;
                }
                assert_eq!(status, 200, "{name} {uri} {body}");
                let found: serde_json::Value = serde_json::from_str(&body).unwrap();
                let found = found[list].as_array().unwrap();
                if list == "marks" {
                    assert_eq!(found.is_empty(), name == "nobody", "{name} {found:?}");
                } else {
                    assert_eq!(found.len(), count, "{name} {uri} {body}");
                }
                assert!(
                    name == "eva" || !body.contains("\"cam\""),
                    "{name} {uri} {body}"
                );
            }
        }
        let people = get("ben", "/api/people").await.1;
        assert!(
            people.contains("Anna") && !people.contains("Van"),
            "{people}"
        );
        assert!(people.contains("\"pictures\":[]"), "{people}");
        // Unseen events are counted without those of other cameras.
        f.app.seen.set("ben", T0);
        f.app.seen.set("eva", T0);
        let count = async |name: &str| {
            let body = get(name, "/api/cameras").await.1;
            let found: serde_json::Value = serde_json::from_str(&body).unwrap();
            found["new"]["count"].as_i64().unwrap()
        };
        assert_eq!((count("ben").await, count("eva").await), (2, 4));
        let mode = async |name: &str| {
            let body = get(name, "/api/cameras").await.1;
            let found: serde_json::Value = serde_json::from_str(&body).unwrap();
            found["mode"].clone()
        };
        assert!(mode("ben").await.is_null() && !mode("eva").await.is_null());
        let limited = async |name: &str| {
            get(name, "/api/session")
                .await
                .1
                .contains("\"limited\":true")
        };
        assert!(limited("ben").await && !limited("eva").await);
        // Programs that send the password with the request see no more.
        let basic = [("authorization", "Basic YmVuOnB3")];
        assert_eq!(
            f.send("GET", "/metrics", &basic, "").await.status,
            StatusCode::FORBIDDEN
        );

        // A change counts at once, for sessions that are open as well.
        let cookie = f.app.logins.open("eva").unwrap();
        let headers = [
            ("content-type", "application/json"),
            ("cookie", cookie.split(';').next().unwrap()),
        ];
        let set = async |change: serde_json::Value| {
            let uri = "/api/settings/users/ben";
            let a = f.send("PUT", uri, &headers, &change.to_string()).await;
            (a.status.as_u16(), a.body)
        };
        let ben = f.app.logins.open("ben").unwrap();
        let ben = [("cookie", ben.split(';').next().unwrap())];
        let areas = "/api/events/1";
        assert_eq!(
            f.send("GET", areas, &ben, "").await.status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(set(json!({ "cameras": ["cam"] })).await.0, 200);
        assert_eq!(f.send("GET", areas, &ben, "").await.status, StatusCode::OK);
        let (status, body) = set(json!({ "password": "long enough" })).await;
        assert!(
            status == 200 && body.contains(r#""cameras":["cam"]"#),
            "{body}"
        );
        assert_eq!(set(json!({ "cameras": ["../x"] })).await.0, 400);
        assert_eq!(set(json!({ "cameras": null })).await.0, 200);
        assert_eq!(get("ben", "/api/events/3").await.0, 200);
    }

    #[tokio::test]
    async fn messages_are_set_up_and_tried() {
        let f = Fixture::new("");
        // Nobody listens there.
        let rule = json!({ "name": "phone 1", "url": "http://127.0.0.1:9/hunter2", "objects": ["person"] });
        let (status, all) = ask(&f, "POST", "/api/settings/messages", rule).await;
        assert_eq!(status, 200, "{all}");
        assert_eq!(all["messages"][0]["host"], "127.0.0.1");
        let one = "/api/settings/messages/phone%201";
        let (status, tried) = ask(&f, "POST", &format!("{one}/try"), json!(null)).await;
        assert_eq!(status, 400);
        assert!(
            tried["error"]
                .as_str()
                .unwrap()
                .contains("cannot be reached")
        );
        let (_, all) = ask(&f, "PATCH", one, json!({ "from": "22:00", "to": "06:00" })).await;
        assert_eq!(all["messages"][0]["from"], "22:00");
        assert!(all["notices"]["sent"]["phone 1"]["error"].is_string());
        assert!(!all.to_string().contains("hunter2"));
        let (status, wrong) = ask(&f, "PATCH", one, json!({ "from": "late" })).await;
        assert_eq!(status, 400, "{wrong}");
        let (_, all) = ask(&f, "DELETE", one, json!(null)).await;
        assert_eq!(all["messages"], json!([]));
    }

    #[tokio::test]
    async fn messages_follow_whether_somebody_is_at_home() {
        let f = Fixture::new("");
        let mode = async || {
            let all = f.get("/api/cameras").await.body;
            serde_json::from_str::<serde_json::Value>(&all).unwrap()["mode"].clone()
        };
        // The switch is there even while nobody is told anything.
        let now = mode().await;
        assert_eq!(
            (&now["away"], &now["matters"]),
            (&json!(false), &json!(false))
        );
        let f = Fixture::new("[[notify]]\nname='a'\nurl='http://127.0.0.1:9'\nwhen='away'");
        let (status, now) = ask(&f, "PUT", "/api/mode", json!({ "away": true })).await;
        assert_eq!(
            (status, &now["away"], &now["matters"]),
            (200, &json!(true), &json!(true))
        );
        let since = now["since_ms"].clone();
        assert!(since.as_i64().unwrap() > T0);
        // Not longer than a day, and the rest stays as it is.
        let forever = json!({ "quiet_until_ms": i64::MAX });
        let (_, now) = ask(&f, "PUT", "/api/mode", forever).await;
        let until = now["quiet_until_ms"].as_i64().unwrap();
        assert!(until <= now_ms() + DAY_MS && until > now_ms());
        assert_eq!(now["since_ms"], since);
        // It outlasts a restart.
        let kept = mode::Kept::new(f.dir.path().join("mode.json")).now();
        assert_eq!((kept.away, kept.quiet_until_ms), (true, until));
        let (_, now) = ask(&f, "PUT", "/api/mode", json!({ "quiet_until_ms": 0 })).await;
        assert!(now["quiet_until_ms"].is_null());
        let (status, _) = ask(&f, "PUT", "/api/mode", json!({ "gone": true })).await;
        assert_eq!(status, 422);
    }

    #[tokio::test]
    async fn home_and_away_can_switch_by_itself() {
        let f = Fixture::new("");
        let place = "/api/settings/home";
        let (_, home) = ask(&f, "GET", place, json!(null)).await;
        let matters = &home["mode"]["matters"];
        assert_eq!((&home["by"], matters), (&json!("hand"), &json!(false)));
        let every = json!([{ "days": [0, 1, 2, 3, 4, 5, 6], "from": "08:00", "to": "16:30" }]);
        let plan = json!({ "by": "week", "week": every, "timezone": "Europe/Prague" });
        let (status, home) = ask(&f, "PUT", place, plan).await;
        assert_eq!((status, &home["week"]), (200, &every));
        // The switch matters now even without rules.
        assert_eq!(home["mode"]["matters"], true);
        assert_eq!(
            home::Home::new(f.dir.path().join("home.json")).by(),
            home::By::Week
        );
        let wrong = json!({ "week": [{ "days": [], "from": "08:00", "to": "16:30" }] });
        assert_eq!(ask(&f, "PUT", place, wrong).await.0, 400);
        // Nobody knows where this question comes from.
        let phones = format!("{place}/phones");
        let (status, no) = ask(&f, "POST", &phones, json!({ "name": "Anna" })).await;
        assert_eq!(status, 400);
        assert!(no["error"].as_str().unwrap().contains("Wi-Fi"), "{no}");
    }

    #[tokio::test]
    async fn a_message_is_tried_on_what_has_happened() {
        let f = Fixture::new("");
        let place = "/api/settings/rehearse";
        let (status, past) = ask(&f, "POST", place, json!({ "objects": ["person"] })).await;
        assert_eq!((status, &past["count"]), (200, &json!(0)), "{past}");
        let (status, _) = ask(&f, "POST", place, json!({ "from": "late", "to": "06:00" })).await;
        assert_eq!(status, 400);
        let (status, _) = ask(&f, "POST", place, json!({ "objects": ["dragon"] })).await;
        assert_eq!(status, 400);
    }

    #[tokio::test]
    async fn cameras_come_over_from_frigate() {
        let f = Fixture::new("");
        let text = "cameras:\n  cam: { ffmpeg: { inputs: [{ path: 'rtsp://u:hunter2@h/1', roles: [record] }] } }\n  \
                    door: { ffmpeg: { inputs: [{ path: 'rtsp://u:{FRIGATE_PW}@10.2.2.2/1', roles: [record] }, \
                    { path: 'rtsp://u:{FRIGATE_PW}@10.2.2.2/2', roles: [detect] }] } }\n";
        let uri = "/api/settings/frigate";
        let (status, found) = ask(&f, "POST", uri, json!({ "text": text })).await;
        assert_eq!(status, 200);
        assert_eq!(found["missing"], json!(["FRIGATE_PW"]));
        assert_eq!(found["cameras"][0]["known"], "name");
        assert_eq!(found["cameras"][0]["possible"], false);
        assert_eq!(found["cameras"][1]["host"], "10.2.2.2");
        let all =
            json!({ "text": text, "variables": { "FRIGATE_PW": "hunter2" }, "take": ["door"] });
        let (status, after) = ask(&f, "POST", uri, all).await;
        assert_eq!(
            (status, after["cameras"].as_array().unwrap().len()),
            (200, 2)
        );
        assert_eq!(after["cameras"][1]["sub"], "rtsp://10.2.2.2/2");
        assert_eq!(after["cameras"][1]["has_password"], true);
        assert_eq!(
            ask(&f, "POST", uri, json!({ "text": "hunter2: [" }))
                .await
                .0,
            400
        );
    }

    #[tokio::test]
    async fn the_login_stays_as_long_as_the_network_can_ask() {
        let listen = "[api]\nlisten='0.0.0.0:8080'\n";
        let f = Fixture::new(&format!("{listen}{}", with_user()));
        let cookie = f.app.logins.open("eva").unwrap();
        let cookie = [
            ("content-type", "application/json"),
            ("cookie", cookie.split(';').next().unwrap()),
        ];
        // Somebody edits the file, but does not start the program again.
        let text = std::fs::read_to_string(&f.app.place.config).unwrap();
        let local = text.replace("0.0.0.0", "127.0.0.1");
        std::fs::write(&f.app.place.config, &local).unwrap();
        let save = r#"{"storage":{"keep_days":9}}"#;
        let saved = f.send("PATCH", "/api/settings", &cookie, save).await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
        let gone = f
            .send("DELETE", "/api/settings/users/eva", &cookie, "")
            .await;
        assert_eq!(gone.status, StatusCode::BAD_REQUEST, "{}", gone.body);

        let nobody = local.split("[[api.user]]").next().unwrap().to_owned();
        let camera = &local[local.find("[[camera]]").unwrap()..];
        std::fs::write(&f.app.place.config, nobody + camera).unwrap();
        let saved = f.send("PATCH", "/api/settings", &cookie, save).await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
        let stranger = f.get("/api/settings").await;
        assert_eq!(stranger.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn one_device_cannot_keep_the_others_from_logging_in() {
        let f = Fixture::new(&with_user());
        let log_in = |from: [u8; 4], password: &str| {
            let request = Request::builder()
                .method("POST")
                .uri("/api/login")
                .header("host", "nvr:8080")
                .header("content-type", "application/json")
                .extension(ConnectInfo(SocketAddr::from((from, 5000))))
                .body(Body::from(format!(
                    "{{\"name\":\"eva\",\"password\":\"{password}\"}}"
                )))
                .unwrap();
            let router = f.router.clone();
            async move { router.oneshot(request).await.unwrap().status() }
        };
        let bad: Vec<_> = (0..20)
            .map(|_| tokio::spawn(log_in([10, 0, 0, 66], "no")))
            .collect();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log_in([10, 0, 0, 5], "pw").await, StatusCode::NO_CONTENT);
        let mut refused = 0;
        for one in bad {
            let status = one.await.unwrap();
            refused += i32::from(status == StatusCode::TOO_MANY_REQUESTS);
        }
        assert!(refused >= 15, "{refused}");
    }
}
