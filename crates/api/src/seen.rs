//! Up to when each person has looked through the events.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::login::Sight;
use crate::{Failure, Shared, now_ms};

/// More are not counted, "99+" says enough.
const MOST: u32 = 100;

/// Kept in a small file. Losing it costs nothing but a mark.
pub struct Seen {
    path: PathBuf,
    until: Mutex<BTreeMap<String, i64>>,
}

impl Seen {
    pub fn new(path: PathBuf) -> Self {
        let known = std::fs::read(&path).ok();
        let known = known.and_then(|text| serde_json::from_slice(&text).ok());
        Self {
            path,
            until: Mutex::new(known.unwrap_or_default()),
        }
    }

    /// Who comes for the first time has nothing to catch up with.
    fn until(&self, user: &str) -> i64 {
        let known = {
            let until = self.until.lock().unwrap_or_else(PoisonError::into_inner);
            until.get(user).copied()
        };
        known.unwrap_or_else(|| {
            let now = now_ms();
            self.set(user, now);
            now
        })
    }

    pub fn set(&self, user: &str, ms: i64) {
        let mut until = self.until.lock().unwrap_or_else(PoisonError::into_inner);
        until.insert(user.to_owned(), ms);
        let text = json!(*until).to_string();
        if let Err(e) = config::write_private(&self.path, &text) {
            warn!("cannot remember which events were seen: {e}");
        }
    }
}

/// Without logins everybody is the same person.
fn who(app: &Shared, headers: &HeaderMap) -> String {
    app.logins.user(headers).unwrap_or_default()
}

/// How many events there are that this person has not seen.
pub async fn new(app: &Shared, headers: &HeaderMap, sight: &Sight) -> Value {
    if !app.config().storage.events_db().exists() {
        return Value::Null;
    }
    let until = app.seen.until(&who(app, headers));
    // The page shows no events of cameras that are gone.
    let config = app.config();
    let names = config.cameras.iter().map(|c| c.name.clone());
    let cameras: Vec<_> = names.filter(|c| sight.sees(c)).collect();
    let count = move |db: &events::Events| db.count_since(until, MOST, Some(&cameras));
    let count = app.events.query(count).await.unwrap_or_default();
    json!({ "until_ms": until, "count": count })
}

#[derive(Deserialize)]
pub struct Until {
    until_ms: i64,
}

pub async fn mark(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(given): Json<Until>,
) -> Result<Json<Value>, Failure> {
    let user = who(&app, &headers);
    let until = given.until_ms.clamp(0, now_ms());
    let app = app.clone();
    let set = move || app.seen.set(&user, until);
    let _ = tokio::task::spawn_blocking(set).await;
    Ok(Json(json!({ "until_ms": until })))
}
