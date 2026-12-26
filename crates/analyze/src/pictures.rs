//! Pictures for the web server when somebody asks: what a camera sees now, or what it
//! saw at some moment. Nothing is made in advance.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};
use events::DetectState;
use serde::Deserialize;
use serde_json::json;
use tracing::{debug, warn};

use crate::learn::listen;
use crate::sharp::Recording;
use crate::state::State;
use crate::thumbnail::{Raw, whole};

/// A camera sends several pictures in a second. One that sends none has no picture.
const NEXT_WITHIN: Duration = Duration::from_secs(3);
/// The web server asks at once, anything slower is broken.
const PATIENCE: Duration = Duration::from_secs(2);
/// After a crash.
const PAUSE: Duration = Duration::from_secs(1);
const LONGEST_QUESTION: u64 = 4096;
/// A file is in the index when it is finished, and lasts ten seconds.
const RECORDED_MS: i64 = 15_000;

#[derive(Debug, PartialEq, Deserialize)]
struct Wanted {
    camera: String,
    /// Now if it is missing.
    at: Option<i64>,
    /// Of the longer side, in pixels. It never gets larger than it was.
    #[serde(default)]
    size: u16,
    /// Nobody wants a picture. What the camera shows is right, although it is new.
    #[serde(default)]
    right: bool,
}

pub struct Pictures {
    stop: Arc<AtomicBool>,
    socket: PathBuf,
    pub thread: JoinHandle<Result<()>>,
}

impl Pictures {
    pub fn start(socket: PathBuf, state: Arc<State>, recording: Arc<Recording>) -> Result<Self> {
        let listener = listen(&socket)?;
        let stop: Arc<AtomicBool> = Arc::default();
        let asked_to_stop = stop.clone();
        let thread = crate::thread("pictures".into(), move || {
            let work = || {
                answer(&listener, &asked_to_stop, |wanted| match wanted.at {
                    _ if wanted.right => {
                        let mut cameras = state.cameras.iter();
                        let camera = cameras.find(|c| c.name == wanted.camera);
                        camera.context("nobody watches this camera")?.accept_view();
                        Ok(None)
                    }
                    Some(ms) => recording.picture(&wanted.camera, ms),
                    // Nobody decodes the video of a camera without detection.
                    None if state.cameras.iter().all(|c| c.name != wanted.camera) => {
                        recording.picture(&wanted.camera, receive::now_ms() - RECORDED_MS)
                    }
                    None => Ok(next(&state, &wanted.camera)),
                });
                Ok(())
            };
            crate::steady("taking pictures", &asked_to_stop, PAUSE, work, |_| ())
        })?;
        Ok(Self {
            stop,
            socket,
            thread,
        })
    }

    /// Asks the thread to end.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // It waits for a question.
        let _ = UnixStream::connect(&self.socket);
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// The next picture that is decoded anyway.
fn next(state: &State, camera: &str) -> Option<Raw> {
    let camera = state.cameras.iter().find(|c| c.name == camera)?;
    // Others wait for their pictures, too.
    if camera.get().state != DetectState::Running {
        return None;
    }
    camera.ask().recv_timeout(NEXT_WITHIN).ok()
}

/// One question at a time: JSON up to the end of the stream, then a JPEG back, or JSON
/// that tells why there is none.
fn answer(
    listener: &UnixListener,
    stop: &AtomicBool,
    mut take: impl FnMut(&Wanted) -> Result<Option<Raw>>,
) {
    let mut one = |mut stream: UnixStream| -> Result<()> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut question = Vec::new();
        (&mut stream)
            .take(LONGEST_QUESTION)
            .read_to_end(&mut question)?;
        let wanted: Wanted = serde_json::from_slice(&question).context("no question")?;
        let picture = take(&wanted).and_then(|raw| {
            raw.map(|raw| whole(&raw, f32::from(wanted.size)))
                .transpose()
        });
        let answer = match picture {
            Ok(Some(jpeg)) => jpeg,
            Ok(None) => json!({ "error": null }).to_string().into_bytes(),
            Err(e) => json!({ "error": format!("{e:#}") })
                .to_string()
                .into_bytes(),
        };
        stream.write_all(&answer)?;
        Ok(())
    };
    loop {
        let stream = listener.accept();
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match stream {
            Ok((stream, _)) => {
                if let Err(e) = one(stream) {
                    debug!("nobody waited for a picture: {e:#}");
                }
            }
            Err(e) => {
                warn!("cannot take a question for a picture: {e}");
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Shutdown;

    use gpu::Colour;

    use super::*;
    use crate::state::CameraState;

    fn raw() -> Raw {
        Raw {
            width: 640,
            height: 480,
            colour: Colour::BT601,
            stretch: 1.0,
            data: vec![126; 640 * 480 * 3 / 2],
        }
    }

    #[test]
    fn whoever_asks_gets_a_picture_or_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("pictures.sock");
        let listener = listen(&socket).unwrap();
        let stop: Arc<AtomicBool> = Arc::default();
        let ends = stop.clone();
        let thread = std::thread::spawn(move || {
            answer(&listener, &ends, |wanted| match wanted.at {
                None => Ok(Some(raw())),
                Some(1) => Ok(None),
                Some(_) => Err(anyhow::anyhow!("a broken file")),
            });
        });
        let ask = |question: &str| {
            let mut stream = UnixStream::connect(&socket).unwrap();
            stream.write_all(question.as_bytes()).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).unwrap();
            answer
        };
        assert_eq!(ask("nonsense"), b"");
        let now = ask(r#"{"camera":"gate","size":320}"#);
        assert!(now.starts_with(&[0xff, 0xd8]) && now.ends_with(&[0xff, 0xd9]));
        let none = ask(r#"{"camera":"gate","size":320,"at":1}"#);
        assert_eq!(none, br#"{"error":null}"#);
        let broken = ask(r#"{"camera":"gate","size":320,"at":2}"#);
        assert_eq!(broken, br#"{"error":"a broken file"}"#);
        stop.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&socket);
        thread.join().unwrap();
    }

    #[test]
    fn the_next_picture_goes_to_whoever_asked() {
        let camera = Arc::new(CameraState::new("gate"));
        let state = State {
            cameras: vec![camera.clone()],
            ..State::default()
        };
        assert!(next(&state, "yard").is_none());
        assert!(camera.asked().is_empty());
        // It sends nothing, so nobody waits for it.
        assert!(next(&state, "gate").is_none());
        assert!(camera.asked().is_empty());
        camera.update(|s| s.state = DetectState::Running);
        let eye = std::thread::spawn(move || {
            let asked = loop {
                if let Some(asked) = camera.asked().pop() {
                    break asked;
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            asked.try_send(raw()).unwrap();
            // One picture for one question.
            assert!(camera.asked().is_empty());
        });
        assert_eq!(next(&state, "gate").unwrap().width, 640);
        eye.join().unwrap();
    }
}
