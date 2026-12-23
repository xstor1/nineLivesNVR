//! What the recordings take and how long the disk is enough.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use index::Usage;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::{DAY_MS, Failure, Shared, now_ms};

const GB: f64 = 1e9;
/// Adding up a month of many cameras takes about a second.
const FRESH: Duration = Duration::from_secs(60);

/// The last answer. The lock is held while adding up, so that many viewers cost
/// no more than one.
pub type Known = tokio::sync::Mutex<Option<(Instant, Vec<Usage>)>>;

pub async fn storage(State(app): State<Shared>) -> Result<Json<Value>, Failure> {
    let mut known = app.usage.lock().await;
    let used = match &*known {
        Some((at, used)) if at.elapsed() < FRESH => used.clone(),
        _ => {
            let since = now_ms() - DAY_MS;
            let used = app.disk.query(move |index| index.usage(since)).await?;
            *known = Some((Instant::now(), used.clone()));
            used
        }
    };
    drop(known);
    let config = app.config();
    let settings = &config.storage;
    // Cameras that are no longer in the configuration take space, too.
    let present = &config.cameras;
    let cameras: Vec<_> = used
        .iter()
        .map(|used| {
            let camera = present.iter().find(|c| c.name == used.camera);
            let other = config.others.iter().find(|o| o.name == used.camera);
            let keep = match (camera, other) {
                (None, Some(other)) => settings.keeping_by(other.keep),
                _ => settings.keeping(camera),
            };
            json!({
                "name": used.camera,
                "title": camera.map(|c| &c.title),
                "bytes": used.bytes,
                "day_bytes": used.recent_bytes,
                "day_ms": used.recent_ms,
                "oldest_ms": used.oldest_ms,
                "keep_days": keep.all,
                "keep_motion_days": keep.motion,
                "keep_events_days": keep.events,
            })
        })
        .collect();
    Ok(Json(json!({
        "cameras": cameras,
        "max_bytes": settings.max_gb.map(|gb| (gb * GB) as u64),
        "min_free_bytes": (settings.min_free_gb * GB) as u64,
    })))
}
