//! Links with which somebody without a login can watch one export, for some days.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::warn;

use crate::log::Told;
use crate::login::{digest, random};
use crate::settings::{Refusal, internal, refuse};
use crate::{DAY_MS, Failure, NOT_FOUND, Shared, exports, now_ms};

/// So many videos are read with one link at once. A browser needs one or two.
pub const MOST_WATCHING: usize = 8;
const MOST: usize = 200;
const LONGEST_DAYS: u32 = 90;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Link {
    /// The link itself is shown once and not kept.
    digest: String,
    export: String,
    until_ms: i64,
}

pub struct Links {
    path: PathBuf,
    list: Mutex<Vec<Link>>,
    /// Held while the disk is busy, which nobody who only asks waits for. Whether the
    /// disk still has something that is over here.
    writing: Mutex<bool>,
    /// How many read with each link right now.
    reading: Mutex<HashMap<String, usize>>,
}

/// Somebody who reads with a link, until this is dropped.
struct Reading {
    app: Shared,
    link: String,
}

impl Reading {
    fn begin(app: &Shared, token: &str) -> Option<Self> {
        let link = digest(token);
        let mut all = app.links.reading();
        let count = all.entry(link.clone()).or_default();
        if *count >= MOST_WATCHING {
            return None;
        }
        *count += 1;
        let app = app.clone();
        Some(Self { app, link })
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        let mut all = self.app.links.reading();
        if let Some(count) = all.get_mut(&self.link) {
            *count -= 1;
            if *count == 0 {
                all.remove(&self.link);
            }
        }
    }
}

impl Links {
    pub fn new(path: PathBuf) -> Self {
        let list = match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                warn!("cannot read the links to exports, none of them works: {e}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self {
            path,
            list: Mutex::new(list),
            writing: Mutex::new(false),
            reading: Mutex::default(),
        }
    }

    /// Makes a link and returns what stands in its address.
    #[cfg(test)]
    pub fn for_test(&self, export: &str, token: &str) -> String {
        let link = Link {
            digest: digest(token),
            export: export.into(),
            until_ms: now_ms() + 60_000,
        };
        assert!(self.set(export, Some(link)).is_ok());
        token.into()
    }

    fn reading(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn list(&self) -> MutexGuard<'_, Vec<Link>> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Until when each export can be watched by a link.
    pub fn until(&self, export: &str) -> Option<i64> {
        let list = self.list();
        let link = list.iter().find(|l| l.export == export)?;
        (link.until_ms > now_ms()).then_some(link.until_ms)
    }

    /// Which export a link opens.
    pub fn export(&self, token: &str) -> Option<(String, i64)> {
        let (digest, now) = (digest(token), now_ms());
        let list = self.list();
        let link = list.iter().find(|l| l.digest == digest)?;
        (link.until_ms > now).then(|| (link.export.clone(), link.until_ms))
    }

    /// Ends the link of an export, and gives it a new one. The disk knows it first. If
    /// that fails, an old one is still over here.
    fn set(&self, export: &str, new: Option<Link>) -> Result<(), Refusal> {
        let mut behind = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut wanted = {
            let mut list = self.list();
            let (now, before) = (now_ms(), list.len());
            list.retain(|l| l.export != export && l.until_ms > now);
            *behind |= list.len() != before;
            list.clone()
        };
        if let Some(new) = new {
            if wanted.len() >= MOST {
                return Err(refuse("these are too many links"));
            }
            wanted.push(new);
            *behind = true;
        }
        if !*behind {
            return Ok(());
        }
        config::write_private(&self.path, &json!(wanted).to_string()).map_err(|e| {
            warn!("cannot write the links to exports: {e}");
            let text = "the change of the link cannot be saved";
            Refusal(StatusCode::INTERNAL_SERVER_ERROR, vec![text.into()])
        })?;
        *self.list() = wanted;
        *behind = false;
        Ok(())
    }
}

async fn set(app: &Shared, export: &str, new: Option<Link>) -> Result<(), Refusal> {
    let (app, export) = (app.clone(), export.to_owned());
    let work = move || app.links.set(&export, new);
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| internal())?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    days: u32,
}

/// The only answer that contains the link.
pub async fn create(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<String>,
    Json(wanted): Json<Wanted>,
) -> Result<Json<Value>, Refusal> {
    if !(1..=LONGEST_DAYS).contains(&wanted.days) {
        return Err(refuse("a link works for 1 to 90 days"));
    }
    if !app.logins.required() {
        return Err(refuse(
            "without a login this page opens only on the computer it runs on, so nobody else could use a link. Add a person \
             under Accounts first",
        ));
    }
    if exports::shared(&app, &id).await.is_none() {
        return Err(Refusal(NOT_FOUND.0, vec![NOT_FOUND.1.into()]));
    }
    exports::tell_which(&app, &told, &id).await;
    let token = random().map_err(|_| internal())?;
    let until_ms = now_ms().saturating_add(i64::from(wanted.days) * DAY_MS);
    let link = Link {
        digest: digest(&token),
        export: id.clone(),
        until_ms,
    };
    set(&app, &id, Some(link)).await?;
    Ok(Json(json!({ "token": token, "until_ms": until_ms })))
}

pub async fn remove(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<String>,
) -> Result<StatusCode, Refusal> {
    exports::tell_which(&app, &told, &id).await;
    set(&app, &id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The export is gone, so nobody needs to know whether this worked.
pub async fn forget(app: &Shared, export: &str) {
    let _ = set(app, export, None).await;
}

/// Asked for with every request, so that a link that was ended is over at once.
fn wanted(app: &Shared, token: &str) -> Result<(String, i64), Failure> {
    app.links.export(token).ok_or(NOT_FOUND)
}

pub async fn show(
    State(app): State<Shared>,
    Path(token): Path<String>,
) -> Result<Json<Value>, Failure> {
    let (id, until_ms) = wanted(&app, &token)?;
    let mut export = exports::shared(&app, &id).await.ok_or(NOT_FOUND)?;
    export["until_ms"] = json!(until_ms);
    Ok(Json(export))
}

pub async fn video(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(token): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let (id, _) = wanted(&app, &token)?;
    let text = "too many watch with this link right now";
    let place = Reading::begin(&app, &token);
    let place = place.ok_or(Failure(StatusCode::SERVICE_UNAVAILABLE, text))?;
    let pace = app.shared_pace.clone();
    exports::send(&app, &told, &id, request, pace, place).await
}

pub async fn picture(
    State(app): State<Shared>,
    Path(token): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let (id, _) = wanted(&app, &token)?;
    exports::show_picture(State(app), Path(id), request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ended_link_stays_ended_also_if_the_disk_was_full() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/links.json");
        std::fs::create_dir(dir.path().join("data")).unwrap();
        let links = Links::new(path.clone());
        let link = |export: &str| Link {
            digest: digest(export),
            export: export.into(),
            until_ms: now_ms() + 60_000,
        };
        assert!(links.set("a", Some(link("a"))).is_ok());
        // Nothing can be written.
        std::fs::rename(dir.path().join("data"), dir.path().join("away")).unwrap();
        assert!(links.set("b", Some(link("b"))).is_err());
        assert_eq!(links.until("b"), None);
        assert!(links.set("a", None).is_err());
        assert_eq!(links.until("a"), None);
        // Somebody tries again.
        assert!(links.set("a", None).is_err());
        std::fs::rename(dir.path().join("away"), dir.path().join("data")).unwrap();
        assert!(links.set("a", None).is_ok());
        assert_eq!(Links::new(path).until("a"), None);
    }
}
