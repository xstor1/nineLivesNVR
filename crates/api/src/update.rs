//! Whether there is a new version, and the wish to have it. What follows from the wish is not
//! done here: the web has no access to Docker. A helper outside of the containers looks for the
//! request, see `update/helper.sh` and `docs/adr/0030-updates-from-the-page.md`.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::log::Told;
use crate::{Failure, Shared, now_ms};

/// Empty files beside the data. The helper looks only whether they are there.
const START: &str = "update-start";
const LOOK: &str = "update-look";
/// Longer than any computer builds. The helper was cut off and has not begun again.
const LONGEST_MS: i64 = 6 * 3_600_000;
const LARGEST: u64 = 64 << 10;
const MOST_NEWS: usize = 30;

/// What the helper has told last. Times are in milliseconds.
#[derive(Debug, Default, Clone, PartialEq)]
struct Known {
    running: Option<i64>,
    looked: Option<i64>,
    problem: Option<String>,
    newest: Option<String>,
    /// How many changes there are that do not run here.
    count: u32,
    /// What was tried last, when that ended and why it did not work.
    tried: Option<String>,
    ended: Option<i64>,
    failed: Option<String>,
}

fn text(file: &Path) -> Option<String> {
    let mut text = Vec::new();
    let file = File::open(file).ok()?;
    file.take(LARGEST).read_to_end(&mut text).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

impl Known {
    /// `None` if nobody would hear a request.
    fn read(place: Option<&Path>, now: i64) -> Option<Self> {
        let text = text(&place?.join("state"))?;
        let mut known = Self::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let some = Some(value.trim().to_owned()).filter(|v| !v.is_empty());
            let time = || Some(value.trim().parse::<i64>().ok()?.saturating_mul(1000));
            match name {
                "running" => known.running = time().filter(|t| now.saturating_sub(*t) < LONGEST_MS),
                "looked" => known.looked = time(),
                "ended" => known.ended = time(),
                "count" => known.count = value.trim().parse().unwrap_or(0),
                "problem" => known.problem = some,
                "newest" => known.newest = some,
                "tried" => known.tried = some,
                "failed" => known.failed = some,
                _ => {}
            }
        }
        Some(known)
    }
}

/// The new version for the menu. One that did not work here is not offered again and again.
pub fn newer(place: Option<&Path>) -> Option<String> {
    let known = Known::read(place, now_ms())?;
    let refused = known.failed.is_some() && known.tried == known.newest;
    known.newest.filter(|_| known.count > 0 && !refused)
}

/// Since when a request waits.
fn asked(data: &Path, name: &str) -> Option<i64> {
    let time = data.join(name).symlink_metadata().ok()?.modified().ok()?;
    i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn state(place: Option<&Path>, data: &Path) -> Value {
    let version = std::env::var("NVR_BUILD").ok().filter(|b| !b.is_empty());
    let Some(known) = Known::read(place, now_ms()) else {
        return json!({ "possible": false, "version": version });
    };
    let news = place
        .and_then(|p| text(&p.join("news")))
        .unwrap_or_default();
    let news: Vec<_> = news.lines().take(MOST_NEWS).collect();
    json!({
        "possible": true,
        "version": version,
        "now_ms": now_ms(),
        "newest": known.newest,
        "count": known.count,
        "news": if known.count > 0 { news } else { Vec::new() },
        "looked_ms": known.looked,
        "problem": known.problem,
        "running_ms": known.running,
        "asked_ms": asked(data, START),
        "looking_ms": asked(data, LOOK),
        "ended_ms": known.ended,
        "failed": known.failed,
    })
}

pub async fn show(State(app): State<Shared>) -> Json<Value> {
    let data = app.config().storage.data.clone();
    Json(state(app.place.update.as_deref(), &data))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wish {
    /// Otherwise it is only looked whether there is something new.
    #[serde(default)]
    start: bool,
}

pub async fn ask(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Json(wish): Json<Wish>,
) -> Result<Json<Value>, Failure> {
    if !wish.start {
        told.nothing();
    }
    let refuse = |why| Err(Failure(StatusCode::CONFLICT, why));
    let place = app.place.update.as_deref();
    let data = app.config().storage.data.clone();
    let Some(known) = Known::read(place, now_ms()) else {
        return refuse("updates from the page are not set up on this server");
    };
    if known.running.is_some() || asked(&data, START).is_some() {
        return refuse("an update is running already");
    }
    if wish.start && known.count == 0 {
        return refuse("there is no new version");
    }
    let name = if wish.start { START } else { LOOK };
    let (file, new) = (data.join(name), known.newest.unwrap_or_default());
    let left = tokio::task::spawn_blocking(move || config::write_private(&file, "")).await;
    if let Ok(Err(e)) = &left {
        warn!("cannot ask for an update: {e}");
    }
    if !matches!(left, Ok(Ok(()))) {
        let why = "the request could not be written, see the log of the server";
        return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, why));
    }
    if wish.start {
        told.about(&new);
    }
    Ok(Json(state(place, &data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_helper_tells_is_understood_and_nonsense_does_no_harm() {
        let dir = tempfile::tempdir().unwrap();
        let place = Some(dir.path());
        let now = 1_800_000_000_000;
        assert_eq!(Known::read(None, now), None);
        assert_eq!(Known::read(place, now), None);
        assert_eq!(newer(place), None);

        let write = |text: &[u8]| std::fs::write(dir.path().join("state"), text).unwrap();
        write(b"running=\nlooked=1799999000\nproblem=\nnewest=abc1234\ncount=3\ntried=\nended=\nfailed=\n");
        let known = Known::read(place, now).unwrap();
        let expected = Known {
            looked: Some(1_799_999_000_000),
            newest: Some("abc1234".into()),
            count: 3,
            ..Known::default()
        };
        assert_eq!(known, expected);
        assert_eq!(newer(place).as_deref(), Some("abc1234"));

        // One that was taken back is no news until there is another one.
        write(b"newest=abc1234\ncount=3\ntried=abc1234\nfailed=No camera=recorded\n");
        let known = Known::read(place, now).unwrap();
        assert_eq!(known.failed.as_deref(), Some("No camera=recorded"));
        assert_eq!(newer(place), None);
        write(b"newest=def5678\ncount=4\ntried=abc1234\nfailed=x\n");
        assert_eq!(newer(place).as_deref(), Some("def5678"));

        // It was cut off long ago.
        write(b"running=1799990000\n");
        assert!(Known::read(place, now).unwrap().running.is_some());
        write(b"running=1799900000\n");
        assert_eq!(Known::read(place, now).unwrap().running, None);

        write(b"\xff\x00=\ncount=-1\nrunning=99999999999999999999\nlooked=9223372036854775807\nnothing");
        let known = Known::read(place, now).unwrap();
        assert_eq!((known.count, known.running), (0, None));
    }
}
