//! What a camera sees now, or saw at some moment, as a JPEG. The analysis makes it,
//! because it has the pictures and the card.

use std::path::Path as File;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tracing::warn;

use crate::question::JPEG;
use crate::{Failure, NOT_FOUND, Shared, check_camera};

/// Of the longer side, in pixels.
const SIZE: u16 = 1280;
const SIZES: std::ops::RangeInclusive<u16> = 64..=1920;
/// A page with many cameras asks for all of them at once, and they take turns.
const PATIENCE: Duration = Duration::from_secs(10);
const LARGEST: u64 = 8 << 20;
/// The recording has the last moments a little later. Until then the picture of now
/// will do.
const JUST_NOW_MS: i64 = 5_000;
/// Clocks differ.
const AHEAD_MS: i64 = 60_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    /// Now if it is missing.
    at: Option<i64>,
    size: Option<u16>,
}

async fn talk(socket: &File, question: &Value) -> std::io::Result<Vec<u8>> {
    let mut stream = UnixStream::connect(socket).await?;
    stream.write_all(question.to_string().as_bytes()).await?;
    stream.shutdown().await?;
    let mut answer = Vec::new();
    stream.take(LARGEST).read_to_end(&mut answer).await?;
    Ok(answer)
}

/// `None` if there is no picture of that moment.
pub async fn take(
    app: &Shared,
    camera: &str,
    at: Option<i64>,
    size: Option<u16>,
) -> Result<Option<Vec<u8>>, Failure> {
    let now = crate::now_ms();
    if at.is_some_and(|at| at > now + AHEAD_MS) {
        return Ok(None);
    }
    let at = at.filter(|at| now - at > JUST_NOW_MS);
    let socket = app.config().storage.pictures_socket();
    let question = json!({ "camera": camera, "at": at, "size": size.unwrap_or(SIZE) });
    let ask = async {
        let _turn = app.picture.lock().await;
        talk(&socket, &question).await
    };
    let problem = match tokio::time::timeout(PATIENCE, ask).await {
        Ok(Ok(jpeg)) if jpeg.starts_with(&JPEG) => return Ok(Some(jpeg)),
        Ok(Ok(answer)) => match serde_json::from_slice::<Value>(&answer) {
            Ok(answer) if answer["error"].is_null() => return Ok(None),
            Ok(answer) => answer["error"].to_string(),
            Err(_) => "no answer".to_owned(),
        },
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer in time".to_owned(),
    };
    warn!("no picture of {camera}: {problem}");
    Err(Failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "there is no picture right now, the detection has to run for it",
    ))
}

/// Somebody says that what the camera shows now is right, although it is new.
pub async fn accept(
    State(app): State<Shared>,
    Path(camera): Path<String>,
) -> Result<StatusCode, Failure> {
    check_camera(&camera)?;
    if !(app.cameras().iter()).any(|c| c.name == camera && c.watches_view()) {
        return Err(NOT_FOUND);
    }
    let socket = app.config().storage.pictures_socket();
    let question = json!({ "camera": camera, "right": true });
    let told = tokio::time::timeout(PATIENCE, talk(&socket, &question)).await;
    let told = told.ok().and_then(Result::ok);
    let answer = told.and_then(|a| serde_json::from_slice::<Value>(&a).ok());
    match answer {
        Some(answer) if answer["error"].is_null() => Ok(StatusCode::NO_CONTENT),
        _ => Err(Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "the detection has to run for this",
        )),
    }
}

pub async fn show(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(wanted): Query<Wanted>,
) -> Result<Response, Failure> {
    check_camera(&camera)?;
    if app.cameras().iter().all(|c| c.name != camera) {
        return Err(NOT_FOUND);
    }
    if wanted.at.is_some_and(|at| at < 0) || wanted.size.is_some_and(|s| !SIZES.contains(&s)) {
        return Err(Failure(
            StatusCode::BAD_REQUEST,
            "at is in milliseconds since 1970, and size from 64 to 1920",
        ));
    }
    let picture = take(&app, &camera, wanted.at, wanted.size).await?;
    let headers = [
        (header::CONTENT_TYPE, "image/jpeg"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    Ok((headers, picture.ok_or(NOT_FOUND)?).into_response())
}
