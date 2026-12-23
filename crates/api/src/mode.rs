//! Whether people are at home and want messages. It is a switch and no setting:
//! changing a setting would restart the analysis.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use config::{Config, When};
use notify::{LONGEST_PAUSE_MS, Mode};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{info, warn};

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
        let _turn = self.changing.lock();
        let mode = self.now();
        let mut new = mode;
        if let Some(away) = wanted.away.filter(|away| *away != mode.away) {
            (new.away, new.since_ms) = (away, now);
        }
        if let Some(until) = wanted.quiet_until_ms {
            new.quiet_until_ms = until.clamp(0, now + LONGEST_PAUSE_MS);
        }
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

/// For the page. `null` while nobody is told about events.
pub fn state(config: &Config, mode: &Mode) -> Value {
    let rules = || config.notify.iter().filter(|r| r.enabled && r.events);
    if rules().next().is_none() {
        return Value::Null;
    }
    json!({
        "away": mode.away,
        "since_ms": mode.since_ms,
        "quiet_until_ms": mode.is_quiet(now_ms()).then_some(mode.quiet_until_ms),
        // Otherwise the switch would do nothing.
        "matters": rules().any(|r| r.when != When::Always),
    })
}

pub async fn change(
    State(app): State<Shared>,
    Json(wanted): Json<Change>,
) -> Result<Json<Value>, Failure> {
    let failed = Failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        "it could not be remembered",
    );
    let mine = app.clone();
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
    Ok(Json(state(&app.config(), &mode)))
}
