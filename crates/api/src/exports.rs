//! Parts of recordings that are kept for good.
//!
//! Each is an ordinary MP4 file with a small description beside it, in a
//! directory where nothing is ever deleted on its own. There is no database, so
//! the directory can be copied, and files from elsewhere can be added to it:
//!
//! ```text
//! gate-1798012800000.mp4    the video
//! gate-1798012800000.json   {"camera":"gate","title":"Gate","name":"Parcel",
//!                            "start_ms":1798012800000,"end_ms":1798012860000,"created_ms":1798013000000}
//! gate-1798012800000.jpg    a small picture, or .webp; may be missing
//! ```

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::path::{Path as FilePath, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures::StreamExt;
use index::{Index, Segment};
use media::Clip;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use tracing::{info, warn};

use crate::clip::{Pace, Stopped};
use crate::log::Told;
use crate::login::Sight;
use crate::{
    DAY_MS, Failure, NOT_FOUND, Period, Shared, check_camera, clip, links, now_ms, playlist,
};

pub const LONGEST_PICTURE: usize = 512 << 10;
const LONGEST_NAME: usize = 100;
const MOST_WAITING: usize = 20;
/// Never filled up by exports, so that the recorder has time to make room.
const LEFT_FREE: u64 = 1_000_000_000;
/// More files than this that cannot be read are not single accidents.
const MOST_UNREAD: usize = 20;
const PICTURES: [&str; 2] = ["jpg", "webp"];

const BAD_NAME: Failure = Failure(StatusCode::BAD_REQUEST, "bad name");
const NOT_SAVED: Failure = Failure(
    StatusCode::INTERNAL_SERVER_ERROR,
    "the directory for exports does not work",
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    camera: String,
    /// What the camera was called then.
    title: String,
    /// Given by a person.
    #[serde(default)]
    name: Option<String>,
    start_ms: i64,
    end_ms: i64,
    #[serde(default)]
    created_ms: i64,
    /// So many times faster than it was, for fast motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speed: Option<u32>,
    /// So much could not be saved, because it was already deleted or damaged.
    #[serde(default, skip_serializing_if = "is_zero")]
    missing_ms: i64,
    /// For so long the picture stands still or falls apart, because packets of the
    /// camera were lost.
    #[serde(default, skip_serializing_if = "is_zero")]
    damaged_ms: i64,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_zero(ms: &i64) -> bool {
    *ms == 0
}

/// An export that is not finished.
struct Job {
    kept: Kept,
    bytes: AtomicU64,
    done: AtomicU64,
    cancelled: AtomicBool,
    error: Mutex<Option<&'static str>>,
}

pub struct Exports {
    directory: Option<PathBuf>,
    jobs: Mutex<BTreeMap<String, Arc<Job>>>,
    /// One after another: they read and write the disk of the recorder.
    turn: Semaphore,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends up in paths.
fn check_id(id: &str) -> Result<(), Failure> {
    let good = (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    good.then_some(()).ok_or(NOT_FOUND)
}

/// The name a person gave, or `None` for an empty one.
fn tidy(name: &str) -> Result<Option<String>, Failure> {
    let name = name.trim();
    if name.chars().count() > LONGEST_NAME || name.chars().any(char::is_control) {
        return Err(BAD_NAME);
    }
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

fn read(directory: &FilePath, id: &str) -> io::Result<Kept> {
    let text = std::fs::read(directory.join(format!("{id}.json")))?;
    Ok(serde_json::from_slice(&text)?)
}

/// Either the old or the new description exists, never a half of one.
fn write(directory: &FilePath, id: &str, kept: &Kept) -> io::Result<()> {
    let part = directory.join(format!("{id}.json.part"));
    let file = File::create(&part)?;
    serde_json::to_writer(&file, kept)?;
    file.sync_all()?;
    std::fs::rename(part, directory.join(format!("{id}.json")))
}

fn remove(directory: &FilePath, id: &str) -> io::Result<()> {
    // The description goes first: without it the rest is not shown.
    for ending in ["json", "mp4", "jpg", "webp", "mp4.part", "json.part"] {
        match std::fs::remove_file(directory.join(format!("{id}.{ending}"))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

fn picture(directory: &FilePath, id: &str) -> Option<PathBuf> {
    let paths = PICTURES.map(|ending| directory.join(format!("{id}.{ending}")));
    paths.into_iter().find(|p| p.is_file())
}

fn describe(directory: &FilePath, id: &str, kept: &Kept, bytes: u64) -> Value {
    json!({
        "id": id,
        "camera": kept.camera,
        "title": kept.title,
        "name": kept.name,
        "start_ms": kept.start_ms,
        "end_ms": kept.end_ms,
        "created_ms": kept.created_ms,
        "speed": kept.speed,
        "missing_ms": kept.missing_ms,
        "damaged_ms": kept.damaged_ms,
        "bytes": bytes,
        "picture": picture(directory, id).is_some(),
        "done": 1.0,
        "error": null,
    })
}

fn finished(directory: &FilePath) -> io::Result<Vec<Value>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if check_id(id).is_err() {
            continue;
        }
        // One unreadable export must not hide the others.
        let video = std::fs::metadata(directory.join(format!("{id}.mp4")));
        match (read(directory, id), video) {
            (Ok(kept), Ok(video)) => found.push(describe(directory, id, &kept, video.len())),
            (Err(e), _) | (_, Err(e)) => warn!("cannot read the export {id}: {e}"),
        }
    }
    Ok(found)
}

impl Exports {
    pub fn new(directory: Option<PathBuf>) -> Self {
        if let Some(directory) = &directory {
            tidy_up(directory);
        }
        Self {
            directory,
            jobs: Mutex::default(),
            turn: Semaphore::new(1),
        }
    }

    pub fn enabled(&self) -> bool {
        self.directory.is_some()
    }

    fn directory(&self) -> Result<PathBuf, Failure> {
        self.directory.clone().ok_or(NOT_FOUND)
    }

    fn job(&self, id: &str) -> Option<Arc<Job>> {
        locked(&self.jobs).get(id).cloned()
    }
}

/// What an interrupted export left behind.
fn tidy_up(directory: &FilePath) {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) => return warn!("exports do not work, {}: {e}", directory.display()),
    };
    for path in entries.flatten().map(|e| e.path()) {
        let name = path.file_name().and_then(|n| n.to_str());
        if let Some(id) = name.and_then(|n| n.strip_suffix(".mp4.part"))
            && !directory.join(format!("{id}.mp4")).exists()
        {
            // Its description may have been written already.
            let _ = std::fs::remove_file(directory.join(format!("{id}.json")));
        }
        if path.extension().is_some_and(|e| e == "part")
            && let Err(e) = std::fs::remove_file(&path)
        {
            warn!("cannot delete {}: {e}", path.display());
        }
    }
}

/// Files are read and written on a thread where that may take long.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|e| Err(io::Error::other(e)))
}

fn failed(e: &io::Error) -> Failure {
    if e.kind() == io::ErrorKind::NotFound {
        return NOT_FOUND;
    }
    warn!("exports: {e}");
    NOT_SAVED
}

pub async fn tell_which(app: &Shared, told: &Told, id: &str) {
    let kept = if let Some(job) = app.exports.job(id) {
        Some(job.kept.clone())
    } else if let Ok(directory) = app.exports.directory() {
        let id = id.to_owned();
        blocking(move || read(&directory, &id)).await.ok()
    } else {
        None
    };
    if let Some(kept) = kept {
        told.about(kept.name.as_deref().unwrap_or_default());
        told.camera(&kept.camera);
    }
}

/// What somebody with a link is told about a finished one, which is less than people
/// with a login know.
pub async fn shared(app: &Shared, id: &str) -> Option<Value> {
    check_id(id).ok()?;
    let (directory, id) = (app.exports.directory().ok()?, id.to_owned());
    let read = move || {
        let video = std::fs::metadata(directory.join(format!("{id}.mp4")))?;
        let all = describe(&directory, &id, &read(&directory, &id)?, video.len());
        let mut told = json!({});
        for name in [
            "title",
            "name",
            "start_ms",
            "end_ms",
            "speed",
            "missing_ms",
            "damaged_ms",
            "bytes",
            "picture",
        ] {
            told[name] = all[name].clone();
        }
        Ok(told)
    };
    blocking(read).await.ok()
}

/// Of which camera an export is, also of one that is not finished.
pub async fn camera(app: &Shared, id: &str) -> Option<String> {
    check_id(id).ok()?;
    if let Some(job) = app.exports.job(id) {
        return Some(job.kept.camera.clone());
    }
    let (directory, id) = (app.exports.directory().ok()?, id.to_owned());
    let kept = blocking(move || read(&directory, &id)).await.ok()?;
    Some(kept.camera)
}

pub async fn list(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
) -> Result<Json<Value>, Failure> {
    let directory = app.exports.directory()?;
    // First these: one that ends now is found in the directory afterwards.
    let jobs = locked(&app.exports.jobs).clone();
    let read = move || {
        let mut found = finished(&directory)?;
        for (id, job) in jobs {
            if found.iter().any(|f| f["id"] == *id) {
                continue;
            }
            let bytes = job.bytes.load(Ordering::Relaxed);
            let mut value = describe(&directory, &id, &job.kept, bytes);
            let done = job.done.load(Ordering::Relaxed) as f64 / bytes.max(1) as f64;
            value["done"] = json!(done.min(0.99));
            value["error"] = json!(*locked(&job.error));
            found.push(value);
        }
        Ok(found)
    };
    let mut found = blocking(read).await.map_err(|e| {
        warn!("exports: {e}");
        NOT_SAVED
    })?;
    found.retain(|f| f["camera"].as_str().is_some_and(|c| sight.sees(c)));
    for export in &mut found {
        let link = export["id"].as_str().and_then(|id| app.links.until(id));
        export["link_until_ms"] = json!(link);
    }
    found.sort_by_key(|f| std::cmp::Reverse(f["start_ms"].as_i64()));
    Ok(Json(json!({ "exports": found })))
}

#[derive(Deserialize)]
pub struct Wanted {
    camera: String,
    from: i64,
    to: i64,
    #[serde(default)]
    name: String,
    speed: Option<u32>,
}

pub async fn create(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Json(wanted): Json<Wanted>,
) -> Result<(StatusCode, Json<Value>), Failure> {
    let directory = app.exports.directory()?;
    let Wanted {
        camera,
        from,
        to,
        speed,
        ..
    } = wanted;
    check_camera(&camera)?;
    Period { from, to }.check(DAY_MS)?;
    if speed.is_some_and(|s| !(2..=3600).contains(&s)) {
        return Err(Failure(StatusCode::BAD_REQUEST, "bad speed"));
    }
    let name = tidy(&wanted.name)?;
    told.about(name.as_deref().unwrap_or_default());
    told.camera(&camera);
    let cameras = app.cameras();
    let title = cameras.iter().find(|c| c.name == camera);
    let title = title.map_or_else(|| camera.clone(), |c| c.title.clone());
    let (wanted, now) = (camera.clone(), now_ms());
    let run = move |index: &Index| index.playable(&wanted, from, to);
    let segments = playlist::decodable(app.index.query(run).await?);
    if segments.is_empty() {
        return Err(NOT_FOUND);
    }
    let job = Arc::new(Job {
        kept: Kept {
            title,
            name,
            start_ms: from,
            end_ms: to,
            created_ms: now,
            speed,
            camera,
            missing_ms: 0,
            damaged_ms: 0,
        },
        bytes: AtomicU64::new(0),
        done: AtomicU64::new(0),
        cancelled: AtomicBool::new(false),
        error: Mutex::new(None),
    });
    let id = {
        let mut jobs = locked(&app.exports.jobs);
        if jobs.len() >= MOST_WAITING {
            return Err(Failure(StatusCode::TOO_MANY_REQUESTS, "too many exports"));
        }
        // The number tells two exports of the same moment apart.
        let free = (now..).map(|n| format!("{}-{from}-{n}", job.kept.camera));
        let id = free.into_iter().find(|id| !jobs.contains_key(id));
        let id = id.ok_or(NOT_SAVED)?;
        jobs.insert(id.clone(), job.clone());
        id
    };
    tokio::spawn(work(app.clone(), directory, id.clone(), job, segments));
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id }))))
}

async fn work(app: Shared, directory: PathBuf, id: String, job: Arc<Job>, parts: Vec<Segment>) {
    let _turn = app.exports.turn.acquire().await;
    let result = make(&app, &directory, &id, &job, parts).await;
    if job.cancelled.load(Ordering::Relaxed) {
        let gone = id.clone();
        if let Err(e) = blocking(move || remove(&directory, &gone)).await {
            warn!("cannot remove a cancelled export: {e}");
        }
        locked(&app.exports.jobs).remove(&id);
        return;
    }
    match result {
        Ok(()) => {
            info!("exported {id}");
            locked(&app.exports.jobs).remove(&id);
        }
        Err((words, e)) => {
            warn!("cannot export {id}: {e}");
            *locked(&job.error) = Some(words);
            let _ =
                blocking(move || std::fs::remove_file(directory.join(format!("{id}.mp4.part"))))
                    .await;
        }
    }
}

type Broken = (&'static str, io::Error);
const UNREADABLE: &str = "the recording cannot be read";
const UNWRITTEN: &str = "it could not be written";

async fn make(
    app: &Shared,
    directory: &FilePath,
    id: &str,
    job: &Arc<Job>,
    parts: Vec<Segment>,
) -> Result<(), Broken> {
    if job.cancelled.load(Ordering::Relaxed) {
        return Ok(());
    }
    let root = app.config().storage.recordings.clone();
    let damaged: Vec<_> = parts.iter().filter_map(Segment::damaged).collect();
    let mut parts: Vec<_> = parts.into_iter().map(|s| (s.path(&root), s)).collect();
    let part = directory.join(format!("{id}.mp4.part"));
    let mut unread = 0;
    let kept = loop {
        match try_once(app, directory, job, &damaged, parts.clone(), &part).await? {
            Tried::Done(kept) => break kept,
            Tried::Cancelled => return Ok(()),
            // The tables at the beginning of the file are wrong without it, so
            // everything begins again. An empty path is never found, and what was
            // recorded then counts as missing.
            Tried::Unread(path, e) => {
                warn!("the export {id} goes on without {}: {e}", path.display());
                unread += 1;
                if unread > MOST_UNREAD {
                    return Err((UNREADABLE, e));
                }
                for (p, _) in parts.iter_mut().filter(|(p, _)| *p == path) {
                    *p = PathBuf::new();
                }
                // The next attempt needs the space.
                let old = part.clone();
                let removed = blocking(move || std::fs::remove_file(old)).await;
                removed.map_err(|e| (UNWRITTEN, e))?;
            }
        }
    };
    let (directory, id) = (directory.to_owned(), id.to_owned());
    let finish = move || {
        // The other way round a video that nobody can see could fill the disk.
        write(&directory, &id, &kept)?;
        std::fs::rename(part, directory.join(format!("{id}.mp4")))
    };
    blocking(finish).await.map_err(|e| (UNWRITTEN, e))
}

enum Tried {
    Done(Kept),
    Cancelled,
    Unread(PathBuf, io::Error),
}

async fn try_once(
    app: &Shared,
    directory: &FilePath,
    job: &Arc<Job>,
    damaged: &[(i64, i64)],
    parts: Vec<(PathBuf, Segment)>,
    part: &FilePath,
) -> Result<Tried, Broken> {
    let (from, to, speed) = (job.kept.start_ms, job.kept.end_ms, job.kept.speed);
    let (clips, asked) = (app.clips.clone(), job.clone());
    let runtime = tokio::runtime::Handle::current();
    let cut = move || {
        // A turn for each file, so that nobody waits for a whole day of video.
        let mut turn = None;
        let go_on = || {
            drop(turn.take());
            turn = runtime.block_on(clips.clone().acquire_owned()).ok();
            !asked.cancelled.load(Ordering::Relaxed)
        };
        match speed {
            Some(speed) => Clip::lapse(&parts, from, to, speed, go_on),
            None => Clip::cut_while(&parts, from, to, go_on),
        }
    };
    let clip = match blocking(cut).await {
        Err(_) if job.cancelled.load(Ordering::Relaxed) => return Ok(Tried::Cancelled),
        clip => clip.map_err(|e| (UNREADABLE, e))?,
    };
    let clip = clip.ok_or_else(|| (UNREADABLE, io::Error::other("nothing is left of it")))?;
    let bytes = clip.bytes();
    job.bytes.store(bytes, Ordering::Relaxed);
    job.done.store(0, Ordering::Relaxed);
    let kept = Kept {
        start_ms: clip.start_ms,
        end_ms: clip.end_ms,
        missing_ms: clip.missing_ms,
        damaged_ms: damaged
            .iter()
            .map(|(a, b)| (b.min(&clip.end_ms) - a.max(&clip.start_ms)).max(0))
            .sum(),
        ..job.kept.clone()
    };

    let space = rustix::fs::statvfs(directory).map_err(|e| (UNWRITTEN, e.into()))?;
    if bytes + LEFT_FREE > space.f_bavail * space.f_frsize {
        return Err((
            "there is not enough space",
            io::ErrorKind::StorageFull.into(),
        ));
    }
    let new = part.to_owned();
    let file = blocking(move || File::create(new)).await;
    let file = file.map_err(|e| (UNWRITTEN, e))?;
    let (step, watched) = (job.clone(), job.clone());
    let copied = clip::copy(
        clip,
        app.pace.clone(),
        file,
        move |n| {
            step.done.fetch_add(n, Ordering::Relaxed);
        },
        move || watched.cancelled.load(Ordering::Relaxed),
    )
    .await;
    match copied {
        _ if job.cancelled.load(Ordering::Relaxed) => Ok(Tried::Cancelled),
        Ok(()) => Ok(Tried::Done(kept)),
        Err(Stopped::Unread(path, e)) => Ok(Tried::Unread(path, e)),
        Err(Stopped::Unwritten(e)) => Err((UNWRITTEN, e)),
    }
}

#[derive(Deserialize)]
pub struct Renamed {
    name: String,
}

pub async fn rename(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<String>,
    Json(renamed): Json<Renamed>,
) -> Result<StatusCode, Failure> {
    let directory = app.exports.directory()?;
    check_id(&id)?;
    let name = tidy(&renamed.name)?;
    tell_which(&app, &told, &id).await;
    told.about(name.as_deref().unwrap_or_default());
    let change = move || {
        let kept = read(&directory, &id)?;
        write(&directory, &id, &Kept { name, ..kept })
    };
    blocking(change).await.map_err(|e| failed(&e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a finished one, and stops one that is being made.
pub async fn delete(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<String>,
) -> Result<StatusCode, Failure> {
    let directory = app.exports.directory()?;
    check_id(&id)?;
    tell_which(&app, &told, &id).await;
    links::forget(&app, &id).await;
    if let Some(job) = app.exports.job(&id) {
        job.cancelled.store(true, Ordering::Relaxed);
        if locked(&job.error).is_none() {
            // Who makes it removes what there is of it.
            return Ok(StatusCode::NO_CONTENT);
        }
        locked(&app.exports.jobs).remove(&id);
    }
    let gone = move || remove(&directory, &id);
    blocking(gone).await.map_err(|e| failed(&e))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn serve(path: PathBuf, request: Request) -> Response {
    match ServeFile::new(path).oneshot(request).await {
        Ok(response) => response.map(Body::new),
        Err(never) => match never {},
    }
}

pub async fn video(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let pace = app.pace.clone();
    send(&app, &told, &id, request, pace, ()).await
}

/// Mostly this is read from the disk of the recorder, so not faster than the pace. What
/// is held is let go with the last byte, or when nobody wants more.
pub async fn send(
    app: &Shared,
    told: &Told,
    id: &str,
    request: Request,
    pace: Pace,
    held: impl Send + 'static,
) -> Result<Response, Failure> {
    let directory = app.exports.directory()?;
    check_id(id)?;
    tell_which(app, told, id).await;
    let whole = serve(directory.join(format!("{id}.mp4")), request).await;
    Ok(whole.map(|body| {
        let pieces = body.into_data_stream().then(move |piece| {
            let _ = &held;
            let pace = pace.clone();
            async move {
                pace.turn(piece.as_ref().map_or(0, Bytes::len)).await;
                piece
            }
        });
        Body::from_stream(pieces)
    }))
}

pub async fn show_picture(
    State(app): State<Shared>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let directory = app.exports.directory()?;
    check_id(&id)?;
    let path = blocking(move || Ok(picture(&directory, &id))).await;
    let path = path.map_err(|e| failed(&e))?.ok_or(NOT_FOUND)?;
    Ok(serve(path, request).await)
}

/// The page draws it from what is on the screen; the server decodes no video.
pub async fn take_picture(
    State(app): State<Shared>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<impl IntoResponse, Failure> {
    let directory = app.exports.directory()?;
    check_id(&id)?;
    if !body.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(Failure(StatusCode::BAD_REQUEST, "not a JPEG picture"));
    }
    let making = app.exports.job(&id).is_some();
    let save = move || {
        if !making {
            read(&directory, &id)?;
        }
        std::fs::write(directory.join(format!("{id}.jpg")), body)
    };
    blocking(save).await.map_err(|e| failed(&e))?;
    Ok(StatusCode::NO_CONTENT)
}
