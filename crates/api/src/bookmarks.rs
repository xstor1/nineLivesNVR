//! Moments that somebody has marked: a person on the page, or another program such as
//! a doorbell or an alarm.

use std::path::Path as File;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use events::{Bookmark, Bookmarks, LONGEST_BOOKMARK_MS};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{error, warn};

use crate::keys::Sent;
use crate::log::Told;
use crate::login::Sight;
use crate::settings::{Refusal, internal, refuse};
use crate::{Failure, NOT_FOUND, Shared, now_ms};

const LONGEST_TEXT: usize = 200;
/// A program that repeats itself within this time means the same thing.
pub const AGAIN_MS: i64 = 30_000;
/// Clocks differ.
const AHEAD_MS: i64 = 60_000;
const MOST: usize = 500;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct New {
    camera: String,
    #[serde(default)]
    text: String,
    /// Now if it is missing.
    start_ms: Option<i64>,
    #[serde(default)]
    seconds: f64,
}

const LOOK_EVERY: Duration = Duration::from_secs(600);

/// A damaged file is put aside. Without this nothing could be marked any more, and the
/// recorder would not know what is worth keeping.
fn renew(path: &File) -> bool {
    if !path.exists() || !Bookmarks::is_damaged(path) {
        return false;
    }
    error!("the bookmarks are damaged and begin anew");
    index::put_aside(path)
        .inspect_err(|e| warn!("cannot put the damaged bookmarks aside: {e}"))
        .is_ok()
}

pub async fn stay_whole(app: Shared) {
    let mut every = tokio::time::interval(LOOK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let _turn = app.changing.lock().await;
        let path = app.config().storage.bookmarks_db();
        let _ = tokio::task::spawn_blocking(move || renew(&path)).await;
    }
}

fn failed(e: &events::Error) -> Refusal {
    warn!("cannot write bookmarks: {e}");
    Refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        vec!["the bookmark cannot be saved".into()],
    )
}

pub async fn add(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    headers: HeaderMap,
    Json(new): Json<New>,
) -> Result<Json<Bookmark>, Refusal> {
    if !sight.sees(&new.camera) || app.cameras().iter().all(|c| c.name != new.camera) {
        let text = "there is no such camera".into();
        return Err(Refusal(StatusCode::NOT_FOUND, vec![text]));
    }
    let words: Vec<_> = new.text.split_whitespace().collect();
    let text = words.join(" ");
    if text.chars().count() > LONGEST_TEXT || text.chars().any(char::is_control) {
        return Err(refuse("the text has at most 200 characters"));
    }
    let now = now_ms();
    let start_ms = new.start_ms.unwrap_or(now);
    if start_ms < 0 {
        return Err(refuse("start_ms is in milliseconds since 1970"));
    }
    if start_ms > now + AHEAD_MS {
        return Err(refuse("start_ms is in the future"));
    }
    if !(0.0..=LONGEST_BOOKMARK_MS as f64 / 1000.0).contains(&new.seconds) {
        return Err(refuse("seconds are between 0 and 86400"));
    }
    let (source, join_ms, by_program) = match app.keys.of(&headers) {
        Sent::Known(key) => (Some(key.name), AGAIN_MS, true),
        _ => (app.logins.user(&headers), 0, false),
    };
    let bookmark = Bookmark {
        id: 0,
        camera: new.camera,
        start_ms,
        end_ms: start_ms + (new.seconds * 1000.0) as i64,
        text,
        source,
    };
    // Whoever marks something on the page knows about it.
    mark(&app, bookmark, join_ms, by_program).await.map(Json)
}

/// Stores a moment and tells about it if it is a new one. A bell can hang up as soon as it
/// has rung, and that must not stop it half way.
pub async fn mark(
    app: &Shared,
    bookmark: Bookmark,
    join_ms: i64,
    tell: bool,
) -> Result<Bookmark, Refusal> {
    let marked = tokio::spawn(mark_at_once(app.clone(), bookmark, join_ms, tell));
    marked.await.map_err(|_| internal())?
}

async fn mark_at_once(
    app: Shared,
    bookmark: Bookmark,
    join_ms: i64,
    tell: bool,
) -> Result<Bookmark, Refusal> {
    let _turn = app.changing.lock().await;
    let path = app.config().storage.bookmarks_db();
    let add = move || {
        let add = || Bookmarks::open(&path)?.add(&bookmark, join_ms);
        match add() {
            Err(_) if renew(&path) => add(),
            other => other,
        }
    };
    let added = tokio::task::spawn_blocking(add).await;
    let added = added.map_err(|_| internal())?;
    let (bookmark, new) = added.map_err(|e| failed(&e))?;
    if new && tell {
        app.notices.marked(bookmark.clone());
    }
    Ok(bookmark)
}

#[derive(Deserialize)]
pub struct Wanted {
    camera: Option<String>,
    #[serde(default)]
    from: i64,
    to: Option<i64>,
}

/// The latest first. If there are more, the next ones end where these began.
pub async fn list(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    Query(wanted): Query<Wanted>,
) -> Result<Json<Value>, Failure> {
    if !app.config().storage.bookmarks_db().exists() {
        return Ok(Json(json!({ "bookmarks": [], "more": false })));
    }
    let cameras = sight.of(wanted.camera.into_iter().collect());
    let (from, to) = (wanted.from, wanted.to.unwrap_or(i64::MAX));
    let list = move |db: &Bookmarks| db.list(&cameras, from, to, MOST + 1);
    let mut found = app.bookmarks.query(list).await?;
    let more = found.len() > MOST;
    found.truncate(MOST);
    Ok(Json(json!({ "bookmarks": found, "more": more })))
}

/// Which camera it is on.
pub async fn camera(app: &Shared, id: &str) -> Option<String> {
    let id: i64 = id.parse().ok()?;
    if !app.config().storage.bookmarks_db().exists() {
        return None;
    }
    let found = app.bookmarks.query(move |db| db.get(id)).await.ok()?;
    found.map(|b| b.camera)
}

pub async fn remove(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, Refusal> {
    let _turn = app.changing.lock().await;
    let path = app.config().storage.bookmarks_db();
    if !path.exists() {
        return Err(gone());
    }
    if let Ok(Some(b)) = app.bookmarks.query(move |db| db.get(id)).await {
        told.about(&b.text);
        told.camera(&b.camera);
    }
    let remove = move || Bookmarks::open(&path)?.remove(id);
    let removed = tokio::task::spawn_blocking(remove).await;
    match removed.map_err(|_| internal())? {
        Ok(true) => Ok(Json(json!({}))),
        Ok(false) => Err(gone()),
        Err(e) => Err(failed(&e)),
    }
}

fn gone() -> Refusal {
    Refusal(NOT_FOUND.0, vec![NOT_FOUND.1.into()])
}
