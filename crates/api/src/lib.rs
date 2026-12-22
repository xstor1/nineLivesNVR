//! HTTP interface and web server.
//!
//! Reads the index of the recorder and never writes to it. Everything here may
//! fail or restart without any effect on recording.

mod live;
mod login;
mod playlist;

use std::path::{Path as FilePath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use config::Config;
use index::{CameraStatus, Index, Segment};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};
use tracing::{info, warn};

pub use live::go2rtc_config;
pub use login::hash_password;

use login::Logins;

/// Without a sign of life for this long, the recorder counts as stopped.
const HEARTBEAT_MS: i64 = 10_000;
const DAY_MS: i64 = 86_400_000;
const MAX_PLAYLIST_MS: i64 = DAY_MS + 3_600_000;
const MAX_RANGES_MS: i64 = 32 * DAY_MS;
const MAX_LIVE: usize = 128;

struct App {
    config: Config,
    logins: Logins,
    /// One password at a time: checking is expensive and guessing must be slow.
    login_queue: Semaphore,
    live: Arc<Semaphore>,
    index: Mutex<Option<Index>>,
}

type Shared = Arc<App>;

/// An error for the browser. Details stay in the log of the server.
struct Failure(StatusCode, &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

const NOT_FOUND: Failure = Failure(StatusCode::NOT_FOUND, "not found");

fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// Runs a query on the index. It is opened when needed, because the recorder may
/// create or replace it at any time.
async fn query<T: Send + 'static>(
    app: Shared,
    run: impl Fn(&Index) -> index::Result<T> + Send + 'static,
) -> Result<T, Failure> {
    let result = tokio::task::spawn_blocking(move || {
        let mut slot = app.index.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = slot.as_ref()
            && let Ok(value) = run(index)
        {
            return Ok(value);
        }
        *slot = None;
        let index = Index::open_read_only(&app.config.storage.recorder_db())?;
        let value = run(&index)?;
        *slot = Some(index);
        Ok::<T, index::Error>(value)
    });
    match result.await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => {
            warn!("cannot read the index: {e}");
            Err(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "index unavailable",
            ))
        }
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal error")),
    }
}

async fn guard(State(app): State<Shared>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let open = !path.starts_with("/api/") || matches!(path, "/api/session" | "/api/login");
    let mut response = if !login::acceptable(request.headers(), app.logins.required()) {
        Failure(StatusCode::FORBIDDEN, "wrong address").into_response()
    } else if !open && app.logins.required() && app.logins.user(request.headers()).is_none() {
        Failure(StatusCode::UNAUTHORIZED, "login required").into_response()
    } else {
        next.run(request).await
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

async fn session(State(app): State<Shared>, headers: HeaderMap) -> impl IntoResponse {
    Json(json!({
        "app": config::APP_NAME,
        "login_required": app.logins.required(),
        "user": app.logins.user(&headers),
    }))
}

#[derive(Deserialize)]
struct Credentials {
    name: String,
    password: config::Secret,
}

async fn log_in(
    State(app): State<Shared>,
    Json(given): Json<Credentials>,
) -> Result<Response, Failure> {
    let busy = Failure(StatusCode::TOO_MANY_REQUESTS, "too many attempts");
    let turn = tokio::time::timeout(Duration::from_secs(10), app.login_queue.acquire()).await;
    let Ok(Ok(_turn)) = turn else {
        return Err(busy);
    };
    let name = given.name.clone();
    let checked = {
        let app = app.clone();
        tokio::task::spawn_blocking(move || app.logins.check(&given.name, given.password.reveal()))
    };
    if !checked.await.unwrap_or(false) {
        warn!("refused a login");
        tokio::time::sleep(Duration::from_secs(1)).await;
        return Err(Failure(StatusCode::UNAUTHORIZED, "wrong name or password"));
    }
    let cookie = app
        .logins
        .open(&name)
        .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal error"))?;
    Ok(([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response())
}

async fn log_out(State(app): State<Shared>, headers: HeaderMap) -> impl IntoResponse {
    let cookie = app.logins.close(&headers);
    ([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct CameraInfo {
    name: String,
    title: String,
    #[serde(flatten)]
    seen: Seen,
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

async fn cameras(State(app): State<Shared>) -> Result<impl IntoResponse, Failure> {
    let names: Vec<_> = app.config.cameras.iter().map(|c| c.name.clone()).collect();
    let result = query(app.clone(), move |index| {
        let cameras: Vec<_> = names
            .iter()
            .map(|n| seen(index, n))
            .collect::<index::Result<_>>()?;
        Ok((index.recorder_status()?.unwrap_or_default(), cameras))
    });
    // Without an index the recorder has never run. The page works nevertheless.
    let (recorder, seen) = result.await.unwrap_or_default();
    let cameras: Vec<_> = app
        .config
        .cameras
        .iter()
        .enumerate()
        .map(|(i, c)| CameraInfo {
            name: c.name.clone(),
            title: c.title.clone(),
            seen: seen.get(i).cloned().unwrap_or_default(),
        })
        .collect();
    Ok(Json(json!({
        "now_ms": now_ms(),
        "recorder": {
            "running": now_ms() - recorder.heartbeat_ms < HEARTBEAT_MS,
            "started_ms": recorder.started_ms,
            "seen_ms": recorder.heartbeat_ms,
            "free_bytes": recorder.free_bytes,
            "error": recorder.error,
        },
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
    let segments = query(app, run).await?;
    Ok(Json(json!({ "ranges": playlist::ranges(&segments) })))
}

async fn hls(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(period): Query<Period>,
) -> Result<impl IntoResponse, Failure> {
    check_camera(&camera)?;
    period.check(MAX_PLAYLIST_MS)?;
    let run = move |index: &Index| index.playable(&camera, period.from, period.to);
    let segments = playlist::decodable(query(app, run).await?);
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
    let path = index::path(&app.config.storage.recordings, &camera, start);
    match ServeFile::new(path).oneshot(request).await {
        Ok(response) => Ok(response.map(Body::new)),
        Err(never) => match never {},
    }
}

#[derive(Deserialize)]
struct Picture {
    #[serde(default)]
    full: bool,
}

async fn live_view(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(picture): Query<Picture>,
    upgrade: WebSocketUpgrade,
) -> Result<Response, Failure> {
    let camera = app.config.cameras.iter().find(|c| c.name == camera);
    let source = live::source(camera.ok_or(NOT_FOUND)?, picture.full);
    let Ok(place) = app.live.clone().try_acquire_owned() else {
        return Err(Failure(StatusCode::SERVICE_UNAVAILABLE, "too many viewers"));
    };
    let go2rtc = app.config.api.go2rtc.clone();
    Ok(upgrade
        .max_message_size(16 << 10)
        .on_upgrade(async move |socket| {
            live::relay(socket, go2rtc, source).await;
            drop(place);
        }))
}

fn router(config: Config, web: &FilePath) -> Result<Router> {
    let app = Arc::new(App {
        logins: Logins::new(config.api.user.clone(), config.api.https)?,
        login_queue: Semaphore::new(1),
        live: Arc::new(Semaphore::new(MAX_LIVE)),
        index: Mutex::new(None),
        config,
    });
    let pages = ServeDir::new(web);
    Ok(Router::new()
        .route("/api/session", get(session))
        .route("/api/login", post(log_in))
        .route("/api/logout", post(log_out))
        .route("/api/cameras", get(cameras))
        .route("/api/cameras/{camera}/recordings", get(recordings))
        .route("/api/cameras/{camera}/playlist.m3u8", get(hls))
        .route("/api/cameras/{camera}/segments/{file}", get(segment))
        .route("/api/cameras/{camera}/live", get(live_view))
        .route("/api/{*rest}", get(async || NOT_FOUND))
        .fallback_service(pages)
        .layer(DefaultBodyLimit::max(16 << 10))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app))
}

/// Serves until SIGTERM or SIGINT.
pub async fn run(config: Config, web: PathBuf) -> Result<()> {
    if !web.join("index.html").exists() {
        warn!("{} has no web pages, only the API works", web.display());
    }
    let address = config.api.listen;
    let router = router(config, &web)?;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;
    info!("listening on http://{address}");
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    // Viewers hold connections open for hours, so do not wait for them.
    tokio::select! {
        result = axum::serve(listener, router) => Ok(result?),
        _ = terminate.recv() => Ok(()),
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_700_000_000_000;

    struct Fixture {
        dir: tempfile::TempDir,
        router: Router,
    }

    struct Answer {
        status: StatusCode,
        headers: HeaderMap,
        body: String,
    }

    impl Fixture {
        fn new(extra: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().display();
            let text = format!(
                "[storage]\nrecordings='{root}/rec'\ndata='{root}'\n{extra}\n\
                 [[camera]]\nname='cam'\ntitle='Gate'\nmain='rtsp://user:hunter2@10.9.8.7/x'"
            );
            let config = Config::parse(&text, |_| None).unwrap();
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
            Self {
                router: router(config, &web).unwrap(),
                dir,
            }
        }

        async fn send(
            &self,
            method: &str,
            uri: &str,
            headers: &[(&str, &str)],
            body: &str,
        ) -> Answer {
            let mut request = Request::builder().method(method).uri(uri);
            if !headers.iter().any(|h| h.0 == "host") {
                request = request.header("host", "localhost:8080");
            }
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let request = request.body(Body::from(body.to_owned())).unwrap();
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
    async fn recordings_can_be_found_and_fetched() {
        let f = Fixture::new("");
        let base = "/api/cameras/cam";
        let (from, to) = (T0 - 1000, T0 + 60_000);
        let found = f
            .get(&format!("{base}/recordings?from={from}&to={to}"))
            .await;
        assert_eq!(
            found.body,
            format!("{{\"ranges\":[[{T0},{}]]}}", T0 + 10_000)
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
    }

    #[tokio::test]
    async fn everything_but_the_page_needs_a_login() {
        let f = Fixture::new(&with_user());
        for path in [
            "/api/cameras".to_owned(),
            "/api/cameras/cam/live".to_owned(),
            format!("/api/cameras/cam/segments/{T0}.mp4"),
            "/api/cameras/cam/playlist.m3u8?from=0&to=1".to_owned(),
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
    async fn page_works_before_the_recorder_ever_ran() {
        let f = Fixture::new("");
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(f.dir.path().join(format!("recorder.db{suffix}")));
        }
        assert_eq!(f.get("/api/cameras").await.status, StatusCode::OK);
        let found = f.get("/api/cameras/cam/recordings?from=0&to=1").await;
        assert_eq!(found.status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
