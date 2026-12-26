//! Whether people are at home and want messages. It is a switch and no setting:
//! changing a setting would restart the analysis.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use config::{Config, When};
use notify::{LONGEST_PAUSE_MS, Mode};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::home::By;
use crate::keys::Sent;
use crate::log::Told;
use crate::{Failure, Shared, now_ms};

/// Kept in a small file, so that it outlasts a restart.
pub struct Kept {
    path: PathBuf,
    mode: Mutex<Mode>,
    /// Held while the disk is busy, which nobody who only asks waits for.
    changing: Mutex<()>,
}

impl Kept {
    pub fn new(path: PathBuf) -> Self {
        let known = std::fs::read(&path).ok();
        let known = known.and_then(|text| serde_json::from_slice(&text).ok());
        Self {
            path,
            mode: Mutex::new(known.unwrap_or_default()),
            changing: Mutex::default(),
        }
    }

    pub fn now(&self) -> Mode {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, wanted: Change, now: i64) -> std::io::Result<Mode> {
        self.save(|mut mode| {
            if let Some(away) = wanted.away {
                mode = mode.turned(away, now, now);
            }
            if let Some(until) = wanted.quiet_until_ms {
                mode.quiet_until_ms = until.clamp(0, now + LONGEST_PAUSE_MS);
            }
            mode
        })
    }

    /// Without anybody who has switched it.
    pub fn turn(&self, away: bool, left_ms: i64, now: i64) -> std::io::Result<Mode> {
        self.save(|mode| mode.turned(away, left_ms, now))
    }

    fn save(&self, change: impl FnOnce(Mode) -> Mode) -> std::io::Result<Mode> {
        let _turn = self.changing.lock();
        let new = change(self.now());
        // Whoever relies on it has to hear if it cannot be remembered.
        config::write_private(&self.path, &json!(new).to_string())?;
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner) = new;
        Ok(new)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    away: Option<bool>,
    /// 0 ends a pause.
    quiet_until_ms: Option<i64>,
}

/// For the page. `null` while nobody is told about events and nothing switches
/// by itself.
pub fn state(config: &Config, mode: &Mode, by: By) -> Value {
    let automatic = by != By::Hand;
    let rules = || config.notify.iter().filter(|r| r.enabled && r.events);
    if rules().next().is_none() && !automatic {
        return Value::Null;
    }
    full(config, mode, by)
}

fn full(config: &Config, mode: &Mode, by: By) -> Value {
    let automatic = by != By::Hand;
    let mut rules = config.notify.iter().filter(|r| r.enabled && r.events);
    json!({
        "away": mode.away,
        "since_ms": mode.since_ms,
        "quiet_until_ms": mode.is_quiet(now_ms()).then_some(mode.quiet_until_ms),
        // Otherwise the switch would do nothing.
        "matters": automatic || rules.any(|r| r.when != When::Always),
        "by": by,
        "left_ms": mode.away.then_some(mode.left_ms),
        "past_ms": mode.past_ms,
    })
}

/// For other programs, which ask also while no rule depends on it.
pub async fn show(State(app): State<Shared>) -> Json<Value> {
    Json(full(&app.config(), &app.mode.now(), app.home.by()))
}

pub async fn change(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    headers: HeaderMap,
    Json(wanted): Json<Change>,
) -> Result<Json<Value>, Failure> {
    let program = matches!(app.keys.of(&headers), Sent::Known(_));
    // Otherwise a program could silence all messages, also those for being away.
    if program && wanted.quiet_until_ms.is_some() {
        return Err(Failure(
            StatusCode::FORBIDDEN,
            "a key only switches between home and away",
        ));
    }
    let failed = Failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        "it could not be remembered",
    );
    let mine = app.clone();
    let (turned, paused) = (wanted.away.is_some(), wanted.quiet_until_ms.is_some());
    let change = move || mine.mode.change(wanted, now_ms());
    let mode = match tokio::task::spawn_blocking(change).await {
        Ok(Ok(mode)) => mode,
        Ok(Err(e)) => {
            warn!("cannot remember whether somebody is at home: {e}");
            return Err(failed);
        }
        Err(_) => return Err(failed),
    };
    info!(mode = mode.name(), "messages were switched");
    let pause = if mode.is_quiet(now_ms()) {
        "paused"
    } else {
        "resumed"
    };
    let done = [turned.then(|| mode.name()), paused.then_some(pause)];
    told.about(&done.into_iter().flatten().collect::<Vec<_>>().join(", "));
    let state = if program { full } else { state };
    Ok(Json(state(&app.config(), &mode, app.home.by())))
}
