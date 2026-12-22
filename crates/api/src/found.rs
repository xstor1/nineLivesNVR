//! Events: what the analysis has found.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use config::Object;
use events::{Event, Events, Filter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::question::{self, ask};
use crate::{Failure, NOT_FOUND, Shared};

const PAGE: u32 = 60;
const MAX_PAGE: u32 = 500;
/// More names than any sensible selection has.
const MAX_NAMES: usize = 200;

/// So long a question waits for others.
const TURN: Duration = Duration::from_secs(10);

const BAD: Failure = Failure(StatusCode::BAD_REQUEST, "bad filter");

/// Lists are separated by commas.
#[derive(Deserialize)]
pub struct Wanted {
    camera: Option<String>,
    object: Option<String>,
    zone: Option<String>,
    min_score: Option<f32>,
    from: Option<i64>,
    to: Option<i64>,
    /// `next` of the previous page.
    before: Option<String>,
    limit: Option<u32>,
    /// `true` leaves out events that the language model doubts.
    #[serde(default)]
    hide_doubtful: bool,
    /// What should be in the picture, in English. The most similar events come
    /// first and there are no further pages.
    text: Option<String>,
}

fn names(list: Option<&str>) -> Result<Vec<&str>, Failure> {
    let names: Vec<_> = list
        .unwrap_or("")
        .split(',')
        .filter(|n| !n.is_empty())
        .collect();
    if names.len() > MAX_NAMES {
        return Err(BAD);
    }
    Ok(names)
}

impl Wanted {
    fn filter(&self) -> Result<Filter, Failure> {
        let object = |name: &str| Object::from_name(name).ok_or(BAD);
        let before = |text: &str| {
            let (start_ms, id) = text.split_once('-')?;
            Some((start_ms.parse().ok()?, id.parse().ok()?))
        };
        let cameras = names(self.camera.as_deref())?;
        if !cameras.iter().all(|c| config::valid_name(c)) {
            return Err(BAD);
        }
        Ok(Filter {
            cameras: cameras.into_iter().map(Into::into).collect(),
            objects: names(self.object.as_deref())?
                .into_iter()
                .map(object)
                .collect::<Result<_, _>>()?,
            zone: self.zone.clone().filter(|z| !z.is_empty()),
            min_score: self.min_score,
            from_ms: self.from,
            to_ms: self.to,
            hide_doubtful: self.hide_doubtful,
            before: match &self.before {
                Some(text) => Some(before(text).ok_or(BAD)?),
                None => None,
            },
            limit: self.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE),
        })
    }
}

pub async fn list(
    State(app): State<Shared>,
    Query(wanted): Query<Wanted>,
) -> Result<Json<Value>, Failure> {
    let mut filter = wanted.filter()?;
    let text = wanted.text.as_deref().map(str::trim).unwrap_or_default();
    if !text.is_empty() {
        return search(&app, filter, text).await;
    }
    let page = filter.limit as usize;
    // One more tells whether there is another page.
    filter.limit += 1;
    let mut events = app.events.query(move |db| db.list(&filter)).await?;
    let more = events.len() > page;
    events.truncate(page);
    let next = events
        .last()
        .filter(|_| more)
        .map(|e| format!("{}-{}", e.start_ms, e.id));
    Ok(Json(json!({ "events": events, "next": next })))
}

async fn search(app: &Shared, filter: Filter, text: &str) -> Result<Json<Value>, Failure> {
    if filter.before.is_some() || text.chars().count() > question::LONGEST {
        return Err(BAD);
    }
    let turn = tokio::time::timeout(TURN, app.questions.clone().acquire_owned());
    let turn = turn.await.ok().and_then(Result::ok);
    let turn = turn.ok_or(Failure(StatusCode::TOO_MANY_REQUESTS, "too many questions"))?;
    let vector = ask(&app.config.storage.questions_socket(), text).await?;
    // The turn belongs to the work: who hangs up early does not get another one.
    let run = move |db: &Events| {
        let _turn = &turn;
        db.find(&filter, &vector)
    };
    let found = app.search.query(run).await?;
    let events: Vec<_> = found
        .into_iter()
        .map(|(event, likeness)| Likely { event, likeness })
        .collect();
    Ok(Json(json!({ "events": events, "next": null })))
}

#[derive(Serialize)]
struct Likely {
    #[serde(flatten)]
    event: Event,
    /// Only good for comparing answers to the same question.
    likeness: f32,
}

pub async fn one(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, Failure> {
    let run = move |db: &Events| Ok((db.get(id)?, db.points(id)?));
    let (event, points) = app.events.query(run).await?;
    let event = event.ok_or(NOT_FOUND)?;
    Ok(Json(json!({ "event": event, "points": points })))
}

pub async fn thumbnail(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, Failure> {
    let run = move |db: &Events| {
        let ended = db.get(id)?.is_some_and(|e| e.end_ms.is_some());
        Ok((db.thumbnail(id)?, ended))
    };
    let (jpeg, ended) = app.events.query(run).await?;
    // While the event goes on, a better picture may replace it.
    let keep = if ended {
        "private, max-age=86400"
    } else {
        "no-cache"
    };
    let kind = [
        (header::CONTENT_TYPE, "image/jpeg"),
        (header::CACHE_CONTROL, keep),
    ];
    Ok((kind, jpeg.ok_or(NOT_FOUND)?))
}
