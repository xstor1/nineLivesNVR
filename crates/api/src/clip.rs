//! A part of a recording as one file to keep or to give away.

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures::stream;
use index::{Index, Segment};
use media::{Clip, Source};
use tokio::time::Instant;
use tracing::warn;

use crate::{Failure, NOT_FOUND, Period, Shared, check_camera, playlist};

/// A camera with 4K makes several GB in this time.
pub const LONGEST_MS: i64 = 3_600_000;
const TURN: Duration = Duration::from_secs(30);
const PIECE: usize = 256 << 10;
/// Bytes per second for all downloads together. The recorder writes to the same
/// disk, and sixteen cameras with 4K need 15 MB/s of it.
const SPEED: u64 = 40_000_000;

/// Spreads the reading of all clips evenly over time.
#[derive(Clone, Default)]
pub struct Pace(Arc<Mutex<Option<Instant>>>);

impl Pace {
    /// When the next piece may be read.
    pub fn next(&self, now: Instant) -> Instant {
        self.take(now, PIECE)
    }

    /// The same for a piece of another size.
    pub fn take(&self, now: Instant, bytes: usize) -> Instant {
        let mut free = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let start = free.map_or(now, |free| free.max(now));
        let takes = Duration::from_nanos(bytes as u64 * 1_000_000_000 / SPEED);
        *free = Some(start + takes);
        start
    }
}

pub async fn clip(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    Query(period): Query<Period>,
) -> Result<Response, Failure> {
    check_camera(&camera)?;
    period.check(LONGEST_MS)?;
    let Period { from, to } = period;
    let run = move |index: &Index| index.playable(&camera, from, to);
    let segments = playlist::decodable(app.index.query(run).await?);
    let root = app.config().storage.recordings.clone();
    let segments: Vec<(PathBuf, Segment)> =
        segments.into_iter().map(|s| (s.path(&root), s)).collect();

    let turn = tokio::time::timeout(TURN, app.clips.clone().acquire_owned()).await;
    let turn = turn.ok().and_then(Result::ok);
    let turn = turn.ok_or(Failure(StatusCode::TOO_MANY_REQUESTS, "too many clips"))?;
    let cut = move || {
        let _turn = turn;
        Clip::cut(&segments, from, to)
    };
    let clip = match tokio::task::spawn_blocking(cut).await {
        Ok(Ok(clip)) => clip.ok_or(NOT_FOUND)?,
        Ok(Err(e)) => {
            warn!("cannot make a clip: {e}");
            return Err(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "the recording cannot be read",
            ));
        }
        Err(_) => return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal error")),
    };
    let headers = [
        (header::CONTENT_TYPE, "video/mp4".to_owned()),
        (header::CONTENT_LENGTH, clip.bytes().to_string()),
        // The page gives it a name, in the time of the person.
        (header::CONTENT_DISPOSITION, "attachment".to_owned()),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    Ok((headers, body(clip, app.pace.clone())).into_response())
}

struct Copying {
    sources: std::vec::IntoIter<Source>,
    now: Option<(Source, File)>,
    done: u64,
}

impl Copying {
    /// The next bytes, or nothing at the end. An error comes with the file.
    fn next(&mut self) -> Result<Option<Bytes>, (PathBuf, io::Error)> {
        loop {
            if let Some((source, file)) = &self.now
                && self.done < source.len
            {
                let mut buffer = vec![0; PIECE];
                let n = source
                    .read(file, self.done, &mut buffer)
                    .map_err(|e| (source.path.clone(), e))?;
                buffer.truncate(n);
                self.done += n as u64;
                return Ok(Some(buffer.into()));
            }
            let Some(source) = self.sources.next() else {
                return Ok(None);
            };
            // Neighbours usually are in the same file.
            let file = match self.now.take() {
                Some((before, file)) if before.path == source.path => file,
                _ => File::open(&source.path).map_err(|e| (source.path.clone(), e))?,
            };
            self.now = Some((source, file));
            self.done = 0;
        }
    }
}

/// Why a clip was not copied.
pub enum Stopped {
    /// This recording is gone or cannot be read.
    Unread(PathBuf, io::Error),
    Unwritten(io::Error),
}

impl From<io::Error> for Stopped {
    fn from(e: io::Error) -> Self {
        Self::Unwritten(e)
    }
}

/// Writes a clip to a file, not faster than all downloads together may be.
pub async fn copy(
    clip: Clip,
    pace: Pace,
    mut file: File,
    copied: impl Fn(u64),
    cancelled: impl Fn() -> bool,
) -> Result<(), Stopped> {
    /// So much waits in memory at most, before the disk has it for certain.
    const SYNC_EVERY: u64 = 64 << 20;
    let mut copying = Copying {
        sources: clip.sources.into_iter(),
        now: None,
        done: 0,
    };
    let mut piece = Some(Bytes::from(clip.header));
    let mut waiting = 0;
    while let Some(bytes) = piece.take() {
        if cancelled() {
            return Ok(());
        }
        let n = bytes.len() as u64;
        waiting += n;
        let sync = waiting >= SYNC_EVERY;
        if sync {
            waiting = 0;
        }
        tokio::time::sleep_until(pace.next(Instant::now())).await;
        let step = move || {
            file.write_all(&bytes)?;
            if sync {
                file.sync_data()?;
            }
            let next = copying.next().map_err(|(p, e)| Stopped::Unread(p, e))?;
            Ok::<_, Stopped>((file, copying, next))
        };
        let done = tokio::task::spawn_blocking(step).await;
        (file, copying, piece) = done.unwrap_or_else(|e| Err(io::Error::other(e).into()))?;
        copied(n);
    }
    let sync = tokio::task::spawn_blocking(move || file.sync_all()).await;
    Ok(sync.unwrap_or_else(|e| Err(io::Error::other(e)))?)
}

/// Read only as fast as the browser takes it. If a file disappears meanwhile, the
/// download fails instead of ending early without a word.
fn body(clip: Clip, pace: Pace) -> Body {
    let copying = Copying {
        sources: clip.sources.into_iter(),
        now: None,
        done: 0,
    };
    let header = stream::iter([Ok(Bytes::from(clip.header))]);
    let video = stream::try_unfold((copying, pace), async |(mut copying, pace)| {
        tokio::time::sleep_until(pace.next(Instant::now())).await;
        let read = move || {
            copying
                .next()
                .map(|bytes| bytes.map(|b| (b, (copying, pace))))
                .map_err(|(_, e)| e)
        };
        tokio::task::spawn_blocking(read)
            .await
            .unwrap_or_else(|e| Err(io::Error::other(e)))
    });
    Body::from_stream(futures::StreamExt::chain(header, video))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_downloads_share_one_speed() {
        let (one, now) = (Pace::default(), Instant::now());
        let other = one.clone();
        let mut last = now;
        for _ in 0..200 {
            one.next(now);
            last = other.next(now);
        }
        let bytes = 399.0 * PIECE as f64;
        let speed = bytes / (last - now).as_secs_f64();
        assert!((speed / SPEED as f64 - 1.0).abs() < 0.01, "{speed}");
        // Time that nobody used is not made up for by a burst.
        let later = last + Duration::from_secs(60);
        assert_eq!(one.next(later), later);
        assert!(one.next(later) > later);
    }
}
