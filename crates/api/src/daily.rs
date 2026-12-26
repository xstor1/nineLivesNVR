//! Sends what happened during the day, once a day.

use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use config::Config;
use events::{DetectState, Filter};
use index::{CameraStatus, Index, RecorderStatus};
use notify::{AllTold, Day, Due, due, summed_up};
use serde_json::{Value, json};
use tracing::warn;

use crate::notices::detection;
use crate::settings::{Refusal, internal, refuse};
use crate::summary::{MOST_EVENTS, highlights};
use crate::{DAY_MS, Shared, now_ms, playlist};

const LOOK: Duration = Duration::from_secs(10);
/// A slow disk or a camera that connects again is no failure worth a headline.
const SILENT_MS: i64 = 60_000;
const LOST_MS: i64 = 120_000;
/// After the computer has started, everything needs some time. Until then the recorder
/// would be silent and no camera there.
const SETTLED: Duration = Duration::from_secs(180);

pub async fn run(app: Shared) {
    let path = app.config().storage.daily_file();
    let told = std::fs::read(&path).ok();
    let told = told.and_then(|text| serde_json::from_slice(&text).ok());
    let mut told: AllTold = told.unwrap_or_default();
    let mut every = tokio::time::interval(LOOK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let begun = Instant::now();
    loop {
        every.tick().await;
        let (config, now) = (app.config(), now_ms());
        let before = told.clone();
        let later = begun.elapsed() < SETTLED || app.mode.now().is_quiet(now);
        let due = due(&config.notify, &mut told, later, now);
        // Before anything is sent: a computer that starts again and again must not
        // send the same each time.
        if told != before {
            let text = json!(told).to_string();
            if let Err(e) = config::write_private(&path, &text) {
                warn!("cannot remember which summary of the day was sent: {e}");
            }
        }
        for due in due {
            let day = look(&app, &config, &due).await;
            app.notices.sender.queue(summed_up(&due, &day), now_ms);
        }
    }
}

/// Sends the one of the last 24 hours now, to see how it looks.
pub async fn attempt(
    State(app): State<Shared>,
    Path(name): Path<String>,
) -> Result<Json<Value>, Refusal> {
    let (config, now) = (app.config(), now_ms());
    let rule = config.notify.iter().find(|r| r.name == name);
    let due = Due {
        rule: (rule.ok_or_else(|| refuse("this message does not exist any more"))?).clone(),
        from_ms: now - DAY_MS,
        to_ms: now,
    };
    let message = summed_up(&due, &look(&app, &config, &due).await);
    let sender = app.notices.sender.clone();
    let sent = tokio::task::spawn_blocking(move || sender.attempt(&message, now_ms)).await;
    sent.map_err(|_| internal())?.map_err(|e| refuse(&e))?;
    Ok(Json(json!({ "ok": true })))
}

/// What is known about that time. What cannot be found out is said or left out: a
/// message with less in it is better than none.
pub(crate) async fn look(app: &Shared, config: &Config, due: &Due) -> Day {
    let about = |c: &&config::Camera| due.rule.covers(&c.name, &config.cameras);
    let cameras: Vec<_> = config.cameras.iter().filter(about).collect();
    let mut day = Day {
        cameras: (cameras.iter())
            .map(|c| (c.name.clone(), c.title.clone()))
            .collect(),
        ..Day::default()
    };
    if cameras.is_empty() && !due.rule.is_everywhere() {
        day.broken.push("None of its cameras is in use".into());
        return day;
    }
    recording(app, config, due, &mut day).await;
    if config.detect.enabled && cameras.iter().any(|c| c.detect.is_some()) {
        seen(app, config, due, &mut day).await;
    }
    day
}

async fn recording(app: &Shared, config: &Config, due: &Due, day: &mut Day) {
    let (from, to, now) = (due.from_ms, due.to_ms, now_ms());
    let wanted: Vec<_> = day
        .cameras
        .iter()
        .map(|(name, title)| {
            let camera = config.cameras.iter().find(|c| c.name == *name);
            let keep = config.storage.keeping(camera).all;
            // Otherwise what is missing may have been deleted as somebody wished.
            let stays = keep.is_none_or(|days| days >= 2.0);
            (name.clone(), title.clone(), stays)
        })
        .collect();
    let look = move |index: &Index| {
        let recorder = index.recorder_status()?.unwrap_or_default();
        let mut cameras = Vec::new();
        for (name, title, stays) in &wanted {
            let status = index.camera_status(name)?.unwrap_or_default();
            let missing = if *stays {
                missing(index, name, &status, from, to)?
            } else {
                0
            };
            cameras.push((title.clone(), status, missing));
        }
        Ok((recorder, cameras))
    };
    let Ok((recorder, cameras)) = app.disk.query(look).await else {
        return day.broken.push("Nothing is being recorded".into());
    };
    day.broken.extend(why_broken(&recorder, &cameras, now));
    day.missing = (cameras.into_iter())
        .map(|(title, _, missing)| (title, missing))
        .collect();
}

fn why_broken(
    recorder: &RecorderStatus,
    cameras: &[(String, CameraStatus, i64)],
    now: i64,
) -> Vec<String> {
    if now - recorder.heartbeat_ms > SILENT_MS {
        return vec!["Nothing is being recorded".into()];
    }
    let mut broken: Vec<_> = (recorder.error.iter())
        .map(|e| format!("The recorder has a problem: {}", e.trim_end_matches('.')))
        .collect();
    // One that has just begun needs some time for the cameras.
    let settled = now - recorder.started_ms >= LOST_MS;
    let lost = cameras.iter().filter(|_| settled);
    let lost = lost.filter(|(_, status, _)| {
        let last = status.last_frame_ms;
        status.state != index::State::Recording && last.is_none_or(|ms| now - ms >= LOST_MS)
    });
    broken.extend(lost.map(|(title, ..)| format!("{title} is not being recorded")));
    broken
}

/// For how long there is no recording of a camera, since it has any.
fn missing(
    index: &Index,
    camera: &str,
    status: &CameraStatus,
    from: i64,
    to: i64,
) -> index::Result<i64> {
    let Some(oldest) = index.oldest(Some(camera), None, 1)?.pop() else {
        return Ok(0);
    };
    let mut at = from.max(oldest.start_ms);
    let mut missing = 0;
    for (start, end) in playlist::ranges(&index.between(camera, from, to)?) {
        missing += (start - at).max(0);
        at = at.max(end);
    }
    // The last seconds are not in a file yet.
    if status.state != index::State::Recording {
        missing += (to - at).max(0);
    }
    Ok(missing)
}

async fn seen(app: &Shared, config: &Config, due: &Due, day: &mut Day) {
    let state = detection(app, config).await;
    let works = state.is_some_and(|(analyzer, cameras)| {
        let now = now_ms();
        let runs = now - analyzer.heartbeat_ms <= SILENT_MS && analyzer.error.is_none();
        // Every change of the settings starts it again, and the models are large.
        let begins = now - analyzer.started_ms < LOST_MS;
        let watched = |s: &events::DetectStatus| s.state == DetectState::Running;
        runs && (begins || cameras.values().any(watched))
    });
    if !works {
        day.broken.push("Detection does not work".into());
    }
    if !config.storage.events_db().exists() {
        return;
    }
    let filter = Filter {
        from_ms: Some(due.from_ms),
        to_ms: Some(due.to_ms),
        cameras: (due.rule.chosen(&config.cameras).into_iter())
            .map(str::to_owned)
            .collect(),
        objects: due.rule.objects.clone(),
        zones: due.rule.zones.clone(),
        came_from: due.rule.came_from.clone(),
        min_kmh: due.rule.min_kmh,
        hide_doubtful: due.rule.checked,
        limit: MOST_EVENTS,
        ..Filter::default()
    };
    let Ok(mut events) = app.search.query(move |db| db.list(&filter)).await else {
        return;
    };
    // The others were in the summary of the day before.
    events.retain(|e| e.start_ms >= due.from_ms);
    events.reverse();
    if let Some(model) = config.describe.clone() {
        // Without the model there are still the numbers.
        let found = highlights(app, config, model, &events).await;
        day.highlights = found.map(|f| f.0).unwrap_or_default();
    }
    day.seen = Some(events);
}
