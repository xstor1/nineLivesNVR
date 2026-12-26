//! Events: what the analysis has found.

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::{Extension, Json};
use config::Object;
use events::{Event, Events, Examples, Filter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::OwnedSemaphorePermit;

use crate::login::Sight;
use crate::people::named;
use crate::question::{self, ask};
use crate::{DAY_MS, Failure, MAX_RANGES_MS, NOT_FOUND, Period, Shared, check_camera};

const PAGE: u32 = 60;
const MAX_PAGE: u32 = 500;
/// More names than any sensible selection has.
const MAX_NAMES: usize = 200;
/// The nights of two months.
const MAX_PERIODS: usize = 62;
const MAX_WORDS: usize = 8;
/// Nobody presses more buttons than this for one question.
const MAX_EXAMPLES: usize = 100;
const MAX_OVERVIEW_MS: i64 = 100 * DAY_MS;
/// More than fits on a screen.
const MAX_PARTS: i64 = 2500;

/// So long a question waits for others.
const TURN: Duration = Duration::from_secs(10);

const NOT_YET: Failure = Failure(
    StatusCode::CONFLICT,
    "nobody knows yet what this event looks like",
);
pub const BAD: Failure = Failure(StatusCode::BAD_REQUEST, "bad filter");

/// Lists are separated by commas.
#[derive(Deserialize)]
pub struct Wanted {
    camera: Option<String>,
    object: Option<String>,
    zone: Option<String>,
    /// Any of these, as JSON, because names of zones may contain anything.
    zones: Option<String>,
    /// Those that were in this one before.
    came_from: Option<String>,
    /// How long an event lasts at least.
    min_ms: Option<i64>,
    /// How fast it was at least, where that is measured.
    min_kmh: Option<f32>,
    /// Times such as `1000-2000`. An event has to overlap one of them.
    periods: Option<String>,
    min_score: Option<f32>,
    from: Option<i64>,
    to: Option<i64>,
    /// `next` of the previous page.
    before: Option<String>,
    /// An event as `START-ID`. The ones after it follow, the oldest first.
    after: Option<String>,
    limit: Option<u32>,
    /// `true` leaves out events that the language model doubts.
    #[serde(default)]
    hide_doubtful: bool,
    /// What should be in the picture, in English. The most similar events come
    /// first and there are no further pages.
    text: Option<String>,
    /// Numbers of events. Those with the most similar object come first, also
    /// without further pages.
    like: Option<String>,
    /// Numbers of events that look similar and are something else.
    unlike: Option<String>,
    /// All of these words have to be in the description.
    words: Option<String>,
    /// Numbers of people, cats and dogs, or `unknown` for faces and animals without a name,
    /// or `clear` for those of them that show who it is.
    person: Option<String>,
    /// Part of a number plate.
    plate: Option<String>,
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

/// Two numbers with a dash between them.
fn numbers(list: Option<&str>) -> Result<Vec<i64>, Failure> {
    let numbers = names(list)?.into_iter().map(|n| n.parse().map_err(|_| BAD));
    let numbers: Vec<_> = numbers.collect::<Result<_, _>>()?;
    if numbers.len() > MAX_EXAMPLES {
        return Err(BAD);
    }
    Ok(numbers)
}

fn pair(text: &str) -> Option<(i64, i64)> {
    let (a, b) = text.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// What to look for in descriptions. Little words say nothing, and one of
/// several backpacks is a backpack.
fn words(text: &str) -> Vec<String> {
    const LITTLE: [&str; 14] = [
        "a", "an", "and", "at", "by", "in", "is", "of", "on", "or", "the", "to", "who", "with",
    ];
    let text = text.to_lowercase();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !LITTLE.contains(w))
        .map(|w| match w.strip_suffix('s') {
            Some(one) if one.len() > 2 && !one.ends_with('s') => one.to_owned(),
            _ => w.to_owned(),
        })
        .take(MAX_WORDS)
        .collect()
}

impl Wanted {
    fn examples(&self) -> Result<Examples, Failure> {
        Ok(Examples {
            like: numbers(self.like.as_deref())?,
            unlike: numbers(self.unlike.as_deref())?,
            look: None,
        })
    }

    /// Only events that this person may see.
    pub fn filter(&self, sight: &Sight) -> Result<Filter, Failure> {
        let object = |name: &str| Object::from_name(name).ok_or(BAD);
        let event = |text: &Option<String>| match text {
            Some(text) => pair(text).map(Some).ok_or(BAD),
            None => Ok(None),
        };
        let mut zones: Vec<String> = match &self.zones {
            Some(json) => serde_json::from_str(json).map_err(|_| BAD)?,
            None => Vec::new(),
        };
        zones.extend(self.zone.clone().filter(|z| !z.is_empty()));
        let periods: Vec<_> = names(self.periods.as_deref())?
            .into_iter()
            .map(|p| pair(p).filter(|(from, to)| from < to).ok_or(BAD))
            .collect::<Result<_, _>>()?;
        let words = words(self.words.as_deref().unwrap_or_default());
        if zones.len() > MAX_NAMES || periods.len() > MAX_PERIODS {
            return Err(BAD);
        }
        if self.before.is_some() && self.after.is_some() {
            return Err(BAD);
        }
        let cameras = names(self.camera.as_deref())?;
        if !cameras.iter().all(|c| config::valid_name(c)) {
            return Err(BAD);
        }
        let mut people = Vec::new();
        let (mut strangers, mut clear) = (false, false);
        for person in names(self.person.as_deref())? {
            match person {
                "unknown" => strangers = true,
                "clear" => (strangers, clear) = (true, true),
                id => people.push(id.parse().map_err(|_| BAD)?),
            }
        }
        let plate = self.plate.as_deref().map(str::trim);
        Ok(Filter {
            people,
            strangers,
            clear,
            plate: plate.filter(|p| !p.is_empty()).map(events::plain_plate),
            cameras: sight.of(cameras.into_iter().map(Into::into).collect()),
            objects: names(self.object.as_deref())?
                .into_iter()
                .map(object)
                .collect::<Result<_, _>>()?,
            zones,
            came_from: self
                .came_from
                .iter()
                .filter(|z| !z.is_empty())
                .cloned()
                .collect(),
            min_score: self.min_score,
            min_ms: self.min_ms,
            min_kmh: self.min_kmh,
            words,
            // The outer limits spare reading everything else.
            from_ms: self.from.or(periods.iter().map(|p| p.0).min()),
            to_ms: self.to.or(periods.iter().map(|p| p.1).max()),
            periods,
            hide_doubtful: self.hide_doubtful,
            before: event(&self.before)?,
            after: event(&self.after)?,
            limit: self.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE),
        })
    }
}

pub async fn list(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    Query(wanted): Query<Wanted>,
) -> Result<Json<Value>, Failure> {
    let mut filter = wanted.filter(&sight)?;
    let text = wanted.text.as_deref().map(str::trim).unwrap_or_default();
    if !text.is_empty() {
        return search(&app, filter, text).await;
    }
    if wanted.like.is_some() {
        let by = wanted.examples()?;
        let turn = turn(&app).await?;
        return compare(&app, &sight, filter, by, turn).await;
    }
    // Only little words, which are in every description.
    if wanted.words.is_some() && filter.words.is_empty() {
        return Ok(Json(json!({ "events": [], "next": null })));
    }
    let page = filter.limit as usize;
    // One more tells whether there is another page.
    filter.limit += 1;
    let mut events = if filter.words.is_empty() {
        app.events.query(move |db| db.list(&filter)).await?
    } else {
        // Reads all descriptions, which takes seconds if there are very many.
        let turn = turn(&app).await?;
        let run = move |db: &Events| {
            let _turn = &turn;
            db.list(&filter)
        };
        app.search.query(run).await?
    };
    let more = events.len() > page;
    events.truncate(page);
    let next = events
        .last()
        .filter(|_| more)
        .map(|e| format!("{}-{}", e.start_ms, e.id));
    let events = named(&app, events).await;
    Ok(Json(json!({ "events": events, "next": next })))
}

async fn compare(
    app: &Shared,
    sight: &Sight,
    filter: Filter,
    by: Examples,
    turn: OwnedSemaphorePermit,
) -> Result<Json<Value>, Failure> {
    if filter.before.is_some() || filter.after.is_some() {
        return Err(BAD);
    }
    if !sight.all() {
        // Being alike would tell something about events of other cameras.
        let ids = [&by.like[..], &by.unlike].concat();
        let get = move |db: &Events| ids.iter().map(|id| db.get(*id)).collect();
        let examples: Vec<Option<Event>> = app.events.query(get).await?;
        let mut cameras = examples.iter().map(|e| e.as_ref().map(|e| &e.camera));
        if !cameras.all(|c| c.is_some_and(|c| sight.sees(c))) {
            return Err(NOT_FOUND);
        }
    }
    let run = move |db: &Events| {
        let _turn = &turn;
        db.alike(&filter, &by)
    };
    let found = app.search.query(run).await?.ok_or(NOT_YET)?;
    Ok(ranked(app, found).await)
}

/// The same for something that was drawn around in a picture, which nobody has to have
/// detected. The picture is only looked at and not kept.
pub async fn compare_picture(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    Query(wanted): Query<Wanted>,
    picture: Bytes,
) -> Result<Json<Value>, Failure> {
    if !picture.starts_with(&question::JPEG) {
        return Err(Failure(StatusCode::BAD_REQUEST, "not a JPEG"));
    }
    let (filter, mut by) = (wanted.filter(&sight)?, wanted.examples()?);
    let socket = app.config().storage.questions_socket();
    let turn = turn(&app).await?;
    by.look = Some(ask(&socket, &picture).await?);
    compare(&app, &sight, filter, by, turn).await
}

impl Wanted {
    /// The filter and its time, which these answers need.
    fn time(&self, sight: &Sight) -> Result<(Filter, Period), Failure> {
        let (Some(from), Some(to)) = (self.from, self.to) else {
            return Err(BAD);
        };
        let period = Period { from, to };
        period.check(MAX_OVERVIEW_MS)?;
        Ok((self.filter(sight)?, period))
    }
}

/// For the time bar: every event, but those that touch each other as one.
pub async fn marks(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    Query(wanted): Query<Wanted>,
) -> Result<Json<Value>, Failure> {
    let (filter, time) = wanted.time(&sight)?;
    let join = (time.to - time.from) / MAX_PARTS;
    let marks = app.search.query(move |db| db.marks(&filter, join)).await?;
    Ok(Json(json!({ "marks": marks })))
}

/// A part of the picture, from 0 to 1.
#[derive(Deserialize)]
pub struct Part {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// When something moved in a part of the picture of a camera.
pub async fn motion(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(period): Query<Period>,
    Query(Part { x, y, w, h }): Query<Part>,
) -> Result<Json<Value>, Failure> {
    check_camera(&camera)?;
    period.check(MAX_RANGES_MS)?;
    let share = |v: f32| (0.0..=1.0).contains(&v);
    if ![x, y, w, h].into_iter().all(share) {
        return Err(BAD);
    }
    let run = move |db: &Events| {
        let area = events::Area { x, y, w, h };
        let ranges = db.moved_in(&camera, &area, period.from, period.to)?;
        Ok((ranges, db.moved_since(&camera)?))
    };
    let (ranges, since) = app.search.query(run).await?;
    Ok(Json(json!({ "ranges": ranges, "since_ms": since })))
}

#[derive(Deserialize)]
pub struct Step {
    step: i64,
}

/// How many events began when, by camera.
pub async fn activity(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    Query(wanted): Query<Wanted>,
    Query(Step { step }): Query<Step>,
) -> Result<Json<Value>, Failure> {
    let (filter, time) = wanted.time(&sight)?;
    if step < 1000 || (time.to - time.from) / step > MAX_PARTS {
        return Err(BAD);
    }
    let run = move |db: &Events| db.activity(&filter, time.from, step);
    let found = app.search.query(run).await?;
    let parts: Vec<_> = found
        .into_iter()
        .map(|(camera, part, count)| json!({ "camera": camera, "part": part, "count": count }))
        .collect();
    Ok(Json(json!({ "parts": parts })))
}

/// The turn belongs to the work: who hangs up early does not get another one.
async fn turn(app: &Shared) -> Result<OwnedSemaphorePermit, Failure> {
    let turn = tokio::time::timeout(TURN, app.questions.clone().acquire_owned());
    let turn = turn.await.ok().and_then(Result::ok);
    turn.ok_or(Failure(StatusCode::TOO_MANY_REQUESTS, "too many questions"))
}

async fn search(app: &Shared, filter: Filter, text: &str) -> Result<Json<Value>, Failure> {
    if filter.before.is_some() || filter.after.is_some() || text.chars().count() > question::LONGEST
    {
        return Err(BAD);
    }
    let turn = turn(app).await?;
    let vector = ask(&app.config().storage.questions_socket(), text.as_bytes()).await?;
    let run = move |db: &Events| {
        let _turn = &turn;
        db.find(&filter, &vector)
    };
    let found = app.search.query(run).await?;
    Ok(ranked(app, found).await)
}

/// The best first, all on one page.
async fn ranked(app: &Shared, found: Vec<(Event, f32)>) -> Json<Value> {
    let (events, likeness): (Vec<_>, Vec<_>) = found.into_iter().unzip();
    let events: Vec<_> = named(app, events)
        .await
        .into_iter()
        .zip(likeness)
        .map(|(event, likeness)| Likely { event, likeness })
        .collect();
    Json(json!({ "events": events, "next": null }))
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
    let event = named(&app, vec![event.ok_or(NOT_FOUND)?]).await.pop();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_words_and_plurals_do_not_matter() {
        assert_eq!(words("A man with the Backpacks"), ["man", "backpack"]);
        assert_eq!(words("dress, bus; red-hat"), ["dress", "bus", "red", "hat"]);
        assert!(words("with a").is_empty());
    }
}
