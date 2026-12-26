//! Names for faces and number plates. They are given here and nowhere else.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::{Extension, Json};
use config::Object;
use events::{Event, Events, People, plain_plate};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::log::Told;
use crate::login::Sight;
use crate::{Failure, NOT_FOUND, Shared};

/// A photograph of a phone. Larger ones are made smaller by the page.
pub const LONGEST_PICTURE: usize = 8 << 20;
const LONGEST_NAME: usize = 60;

const BAD_NAME: Failure = Failure(StatusCode::BAD_REQUEST, "a name has 1 to 60 characters");
const TAKEN: Failure = Failure(StatusCode::CONFLICT, "somebody has this name already");
const BAD_PLATE: Failure = Failure(StatusCode::BAD_REQUEST, "this is not a number plate");
const OTHER_KIND: Failure = Failure(
    StatusCode::BAD_REQUEST,
    "a person cannot be a cat or a dog, or the other way round",
);
const BAD_PICTURE: Failure = Failure(StatusCode::BAD_REQUEST, "this is not a JPEG picture");

fn name(text: &str) -> Result<String, Failure> {
    let words: Vec<_> = text.split_whitespace().collect();
    let name = words.join(" ");
    let fits = (1..=LONGEST_NAME).contains(&name.chars().count());
    (fits && !name.chars().any(char::is_control))
        .then_some(name)
        .ok_or(BAD_NAME)
}

/// Changes something in the file with names, which is created if it is missing.
async fn change<R: Send + 'static>(
    app: &Shared,
    work: impl FnOnce(&mut People) -> events::Result<R> + Send + 'static,
) -> Result<R, Failure> {
    let turn = app.changing.lock().await;
    let path = app.config().storage.known_db();
    let work = tokio::task::spawn_blocking(move || {
        let mut people = People::open(&path)?;
        work(&mut people)
    });
    let result = work.await;
    drop(turn);
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) if e.sqlite_error_code() == Some(events::CONSTRAINT) => Err(TAKEN),
        Ok(Err(e)) => {
            warn!("cannot write names: {e}");
            Err(Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the names cannot be saved",
            ))
        }
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal error")),
    }
}

/// Puts names to faces and plates, and leaves out faces that were deleted. Without them the events are still worth showing.
pub async fn named(app: &Shared, mut events: Vec<Event>) -> Vec<Event> {
    let known = events
        .iter()
        .any(|e| e.recognised.face || e.recognised.plate.is_some());
    if !known || !app.config().storage.known_db().exists() {
        return events;
    }
    let same = events.clone();
    let named = app.people.query(move |db| {
        let mut events = same.clone();
        db.name(&mut events)?;
        Ok(events)
    });
    if let Ok(named) = named.await {
        events = named;
    }
    events
}

pub async fn list(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
) -> Result<Json<Value>, Failure> {
    let (mut people, mut plates) = if app.config().storage.known_db().exists() {
        let read = |db: &People| Ok((db.list()?, db.plates()?));
        app.people.query(read).await?
    } else {
        Default::default()
    };
    if !sight.all() {
        // Names are on the events they see. Pictures may come from any camera.
        people.iter_mut().for_each(|p| p.pictures.clear());
        plates.clear();
    }
    let status = app.events.query(Events::status).await;
    let status = status.map(|(a, _)| a.recognise).unwrap_or_default();
    let wanted = &app.config().recognise;
    Ok(Json(json!({
        "people": people,
        "plates": plates,
        // Pictures on which no face was found.
        "faceless": status.faceless,
        "error": status.error.filter(|_| wanted.any()),
    })))
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

#[derive(Deserialize)]
pub struct New {
    name: String,
    /// A cat or a dog.
    #[serde(default)]
    pet: bool,
}

/// By name, because the number says nothing to anybody.
async fn tell_whom(app: &Shared, told: &Told, id: i64) {
    let people = app.people.query(events::People::list).await;
    if let Some(p) = people.unwrap_or_default().iter().find(|p| p.id == id) {
        told.about(&p.name);
    }
}

pub async fn add(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Json(given): Json<New>,
) -> Result<impl IntoResponse, Failure> {
    let name = name(&given.name)?;
    told.about(&name);
    let id = change(&app, move |db| db.add(&name, given.pet)).await?;
    let id = id.ok_or(TAKEN)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

pub async fn rename(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<i64>,
    Json(given): Json<Named>,
) -> Result<StatusCode, Failure> {
    let name = name(&given.name)?;
    told.about(&name);
    let done = change(&app, move |db| db.rename(id, &name)).await?;
    done.then_some(StatusCode::NO_CONTENT).ok_or(NOT_FOUND)
}

pub async fn remove(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Failure> {
    tell_whom(&app, &told, id).await;
    let done = change(&app, move |db| db.remove(id)).await?;
    done.then_some(StatusCode::NO_CONTENT).ok_or(NOT_FOUND)
}

#[derive(Deserialize)]
pub struct FromEvent {
    event: i64,
}

/// The face of an event belongs to this person, or this is the cat or the dog of the event.
pub async fn add_from_event(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(given): Json<FromEvent>,
) -> Result<impl IntoResponse, Failure> {
    let (event, face) = app
        .events
        .query(move |db| Ok((db.get(given.event)?, db.face(given.event)?)))
        .await?;
    let (event, face) = event.zip(face).ok_or(NOT_FOUND)?;
    let people = app.people.query(events::People::list).await?;
    let whose = people.iter().find(|p| p.id == id).ok_or(NOT_FOUND)?;
    if whose.pet != Object::PETS.contains(&event.object) {
        return Err(OTHER_KIND);
    }
    store(&app, id, face.jpeg).await
}

/// A photograph from elsewhere.
pub async fn add_picture(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    picture: Bytes,
) -> Result<impl IntoResponse, Failure> {
    if !picture.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(BAD_PICTURE);
    }
    store(&app, id, picture.into()).await
}

async fn store(
    app: &Shared,
    person: i64,
    jpeg: Vec<u8>,
) -> Result<(StatusCode, Json<Value>), Failure> {
    let id = change(app, move |db| db.add_picture(person, &jpeg)).await?;
    let id = id.ok_or(NOT_FOUND)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

const JPEG: [(header::HeaderName, &str); 2] = [
    (header::CONTENT_TYPE, "image/jpeg"),
    (header::CACHE_CONTROL, "private, max-age=86400"),
];
/// The one of an event may still be replaced by a better one.
const JPEG_FOR_NOW: [(header::HeaderName, &str); 2] = [
    (header::CONTENT_TYPE, "image/jpeg"),
    (header::CACHE_CONTROL, "no-cache"),
];

pub async fn picture(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, Failure> {
    let picture = app.people.query(move |db| db.picture(id)).await?;
    Ok((JPEG, picture.ok_or(NOT_FOUND)?))
}

pub async fn remove_picture(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Failure> {
    let done = change(&app, move |db| db.remove_picture(id)).await?;
    done.then_some(StatusCode::NO_CONTENT).ok_or(NOT_FOUND)
}

pub async fn face(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, Failure> {
    let face = app.events.query(move |db| db.face(id)).await?;
    Ok((JPEG_FOR_NOW, face.ok_or(NOT_FOUND)?.jpeg))
}

/// This face is blurred or on a television. The analysis deletes it and does not look for
/// another one in this event.
pub async fn refuse_face(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Failure> {
    let event = app.events.query(move |db| db.get(id)).await?;
    let event = event.filter(|e| e.recognised.face).ok_or(NOT_FOUND)?;
    change(&app, move |db| db.refuse(event.id, event.start_ms)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn plate(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, Failure> {
    let plate = app.events.query(move |db| db.plate(id)).await?;
    Ok((JPEG_FOR_NOW, plate.ok_or(NOT_FOUND)?.jpeg))
}

fn plate_text(text: &str) -> Result<String, Failure> {
    let text = text.trim().to_uppercase();
    let fits = (2..=12).contains(&plain_plate(&text).len()) && text.chars().count() <= 16;
    fits.then_some(text).ok_or(BAD_PLATE)
}

pub async fn name_plate(
    State(app): State<Shared>,
    Path(text): Path<String>,
    Json(given): Json<Named>,
) -> Result<StatusCode, Failure> {
    let (text, name) = (plate_text(&text)?, name(&given.name)?);
    change(&app, move |db| db.name_plate(&text, &name)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn forget_plate(
    State(app): State<Shared>,
    Path(text): Path<String>,
) -> Result<StatusCode, Failure> {
    let text = plate_text(&text)?;
    let done = change(&app, move |db| db.forget_plate(&text)).await?;
    done.then_some(StatusCode::NO_CONTENT).ok_or(NOT_FOUND)
}
