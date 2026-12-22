//! Asks the analysis, which has the model, what a question looks like.

use std::path::Path;
use std::time::Duration;

use axum::http::StatusCode;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tracing::warn;

use crate::Failure;

/// The first question after a start may have to wait for the disk.
const PATIENCE: Duration = Duration::from_secs(10);
/// More letters than a sensible question has.
pub const LONGEST: usize = 300;
/// A vector of the largest models has a few thousand numbers.
const LARGEST_ANSWER: u64 = 1 << 20;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer {
    Vector(Vec<f32>),
    Error(String),
}

async fn talk(socket: &Path, question: &str) -> std::io::Result<Answer> {
    let mut stream = UnixStream::connect(socket).await?;
    stream.write_all(question.as_bytes()).await?;
    stream.shutdown().await?;
    let mut answer = Vec::new();
    stream.take(LARGEST_ANSWER).read_to_end(&mut answer).await?;
    Ok(serde_json::from_slice(&answer)?)
}

pub async fn ask(socket: &Path, question: &str) -> Result<Vec<f32>, Failure> {
    let problem = match tokio::time::timeout(PATIENCE, talk(socket, question)).await {
        Ok(Ok(Answer::Vector(vector))) => return Ok(vector),
        Ok(Ok(Answer::Error(e))) => e,
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer in time".to_owned(),
    };
    warn!("cannot search: {problem}");
    Err(Failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "searching does not work right now",
    ))
}
