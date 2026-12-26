//! Notes who has done what: logins, who has watched or taken recordings along, and
//! every change. Nothing waits for it.

use std::collections::HashMap;
use std::path::Path as File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::extract::{MatchedPath, Query, RawPathParams, Request, State};
use axum::http::{Method, StatusCode};
use events::{Deed, Entry};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{error, warn};

use crate::{DAY_MS, Failure, Shared, now_ms};

/// The same thing again within this time is one entry.
const JOIN_MS: i64 = 30 * 60_000;
/// A player asks every few seconds. Once a minute is enough to know how long.
const WATCHING_MS: i64 = 60_000;
const MOST_WAITING: usize = 256;
const MOST_KNOWN: usize = 4096;
const PAGE: usize = 100;
const LONGEST_ABOUT: usize = 200;

/// Questions, and what the page does by itself.
const NO_CHANGE: [&str; 14] = [
    "/api/login",
    "/api/login/passkey",
    "/api/passkeys/new",
    "/api/logout",
    "/api/seen",
    "/api/events/alike",
    // They say themselves by whom they are.
    "/api/bookmarks",
    "/api/exports/{id}/picture",
    "/api/settings/try",
    "/api/settings/find",
    "/api/settings/nearby",
    "/api/settings/rehearse",
    "/api/settings/messages/{name}/try",
    "/api/settings/messages/{name}/day",
];

pub struct Log {
    queue: SyncSender<Entry>,
    /// Taken by the thread that writes.
    waiting: Mutex<Option<Receiver<Entry>>>,
    /// When something that is done all the time was noted.
    lately: Mutex<HashMap<String, i64>>,
    /// Said once and not for every entry.
    overrun: AtomicBool,
}

impl Default for Log {
    fn default() -> Self {
        let (queue, waiting) = sync_channel(MOST_WAITING);
        Self {
            queue,
            waiting: Mutex::new(Some(waiting)),
            lately: Mutex::default(),
            overrun: AtomicBool::new(false),
        }
    }
}

impl Log {
    pub fn note(&self, entry: Entry) {
        let often = matches!(entry.kind, Deed::Live | Deed::Watched | Deed::Saved);
        if often && !self.is_news(&entry) {
            return;
        }
        match self.queue.try_send(entry) {
            Ok(()) => self.overrun.store(false, Ordering::Relaxed),
            Err(TrySendError::Full(_)) if !self.overrun.swap(true, Ordering::Relaxed) => {
                warn!("cannot note as fast as things are done, some are missing in the log");
            }
            Err(_) => {}
        }
    }

    fn is_news(&self, e: &Entry) -> bool {
        let key = format!(
            "{:?}",
            (
                &e.who, e.program, &e.device, e.kind, &e.what, &e.about, &e.cameras, e.from_ms,
                e.to_ms
            )
        );
        let mut lately = self.lately.lock().unwrap_or_else(PoisonError::into_inner);
        let now = e.start_ms;
        let recent = |at: &i64| (0..WATCHING_MS).contains(&(now - at));
        if lately.get(&key).is_some_and(recent) {
            return false;
        }
        if lately.len() >= MOST_KNOWN {
            lately.retain(|_, at| recent(at));
            if lately.len() >= MOST_KNOWN {
                lately.clear();
            }
        }
        lately.insert(key, now);
        true
    }
}

/// Lets a handler say what the address does not tell. Never a value of a setting: that
/// could be a password.
#[derive(Clone, Default)]
pub struct Told(Arc<Mutex<More>>);

#[derive(Clone, Default)]
struct More {
    about: String,
    camera: Option<String>,
    nothing: bool,
}

impl Told {
    fn more(&self) -> MutexGuard<'_, More> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn about(&self, name: &str) {
        name.clone_into(&mut self.more().about);
    }
    pub fn camera(&self, name: &str) {
        self.more().camera = Some(name.to_owned());
    }
    /// It was only a question.
    pub fn nothing(&self) {
        self.more().nothing = true;
    }
}

#[derive(Deserialize, Default)]
struct Asked {
    from: Option<i64>,
    to: Option<i64>,
    /// The page only shows it.
    play: Option<String>,
    /// The page was asked for the file.
    download: Option<String>,
}

/// What a request does, if it is worth noting. Everything that is new and changes
/// something is noted without being listed anywhere.
pub fn deed(request: &Request, params: &RawPathParams) -> Option<Entry> {
    let method = request.method();
    let route = request.extensions().get::<MatchedPath>()?.as_str();
    let asked = Query::<Asked>::try_from_uri(request.uri());
    let asked = asked.map(|Query(asked)| asked).unwrap_or_default();
    let kind = match *method {
        Method::HEAD | Method::OPTIONS => return None,
        Method::GET => match route {
            "/api/cameras/{camera}/live" | "/api/cameras/{camera}/live.mp4" => Deed::Live,
            // A list can be two hours long, so its parts tell for how long somebody watched.
            "/api/cameras/{camera}/playlist.m3u8" | "/api/cameras/{camera}/segments/{file}" => {
                Deed::Watched
            }
            "/api/cameras/{camera}/clip.mp4" if asked.play.is_some() => Deed::Watched,
            "/api/cameras/{camera}/clip.mp4" => Deed::Saved,
            "/api/exports/{id}/video.mp4" | "/api/shared/{token}/video.mp4" => {
                match asked.download {
                    Some(_) => Deed::Saved,
                    None => Deed::Watched,
                }
            }
            _ => return None,
        },
        _ if NO_CHANGE.contains(&route) => return None,
        _ => Deed::Changed,
    };
    let mut entry = Entry::new(kind, now_ms());
    for (name, value) in params {
        match name {
            "camera" => entry.cameras.push(value.to_owned()),
            "name" | "text" => value.clone_into(&mut entry.about),
            _ => {}
        }
    }
    // The link itself is a secret.
    if route.starts_with("/api/shared/") {
        entry.what = "link".into();
    } else if route == "/api/exports/{id}/video.mp4" {
        entry.what = "export".into();
    }
    if kind == Deed::Changed {
        let route = route.trim_start_matches("/api/");
        entry.what = format!("{method} {route}");
    }
    // Elsewhere it means nothing, and somebody could make up one line after the other.
    if kind == Deed::Saved && route.ends_with("/clip.mp4") {
        (entry.from_ms, entry.to_ms) = (asked.from, asked.to);
    }
    Some(entry)
}

/// Adds what is known when the request is through.
pub fn finish(app: &Shared, mut entry: Entry, told: &Told, status: StatusCode) {
    if !status.is_success() && status != StatusCode::SWITCHING_PROTOCOLS {
        return;
    }
    let More {
        about,
        camera,
        nothing,
    } = told.more().clone();
    if nothing {
        return;
    }
    if !about.is_empty() {
        entry.about = about;
    }
    entry.about = entry.about.chars().take(LONGEST_ABOUT).collect();
    entry.cameras.extend(camera);
    app.note(entry);
}

fn renew(path: &File) {
    error!("the log of who did what is damaged and begins anew");
    if let Err(e) = index::put_aside(path) {
        warn!("cannot put it aside: {e}");
    }
}

const LOOK_EVERY: Duration = Duration::from_secs(3600);

/// Writes what is noted, in a thread of its own.
pub fn run(app: &Shared) {
    let waiting = &app.log.waiting;
    let taken = waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(waiting) = taken else { return };
    let mut log = None;
    let mut looked_ms = 0;
    loop {
        let next = match waiting.recv_timeout(LOOK_EVERY) {
            Ok(entry) => Some(entry),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let config = app.config();
        let path = config.storage.log_db();
        let write = |log: &mut Option<events::Log>| {
            let db = match log {
                Some(db) => db,
                none => none.insert(events::Log::open(&path)?),
            };
            next.as_ref().map_or(Ok(()), |entry| db.add(entry, JOIN_MS))
        };
        // Once more, or what was done while the file was busy or damaged is lost.
        for last in [false, true] {
            let Err(e) = write(&mut log) else { break };
            warn!("cannot write who did what: {e}");
            log = None;
            if index::Index::is_corrupt(&e) {
                renew(&path);
            } else if !last {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        let now = now_ms();
        if let Some(db) = &mut log
            && (now - looked_ms).abs() >= 3_600_000
        {
            match db.forget(now - i64::from(config.api.log_days) * DAY_MS) {
                Ok(_) => looked_ms = now,
                Err(e) => warn!("cannot forget who did what long ago: {e}"),
            }
        }
    }
}

#[derive(Deserialize)]
pub struct Wanted {
    /// Separated by commas. Without it all.
    kinds: Option<String>,
    before: Option<i64>,
}

/// Below the settings, so only for those who may change everything.
pub async fn list(
    State(app): State<Shared>,
    Query(wanted): Query<Wanted>,
) -> Result<Json<Value>, Failure> {
    let config = app.config();
    let days = config.api.log_days;
    let kinds = wanted.kinds.unwrap_or_default();
    let kinds: Vec<Deed> = kinds
        .split(',')
        .filter(|k| !k.is_empty())
        .map(|k| Deed::ALL.into_iter().find(|d| d.name() == k))
        .collect::<Option<_>>()
        .ok_or(Failure(StatusCode::BAD_REQUEST, "bad kind"))?;
    if !config.storage.log_db().exists() {
        return Ok(Json(json!({ "entries": [], "more": false, "days": days })));
    }
    let find = move |db: &events::Log| db.list(&kinds, wanted.before, PAGE + 1);
    let mut entries = app.entries.query(find).await?;
    let more = entries.len() > PAGE;
    entries.truncate(PAGE);
    Ok(Json(
        json!({ "entries": entries, "more": more, "days": days }),
    ))
}
