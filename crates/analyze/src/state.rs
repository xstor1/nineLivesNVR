//! Counters and problems shared by the threads of the analysis.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use events::{AnalyzerStatus, DetectStatus, Span};

use crate::queue::lock;

/// Since when a thread has been waiting for the graphics card. A card or driver
/// that hangs never returns from a call, which only another thread can notice.
#[derive(Default)]
pub struct Busy(Mutex<Option<Instant>>);

impl Busy {
    /// Busy until the result is dropped.
    pub fn start(&self) -> impl Drop + use<'_> {
        struct End<'a>(&'a Busy);
        impl Drop for End<'_> {
            fn drop(&mut self) {
                *lock(&self.0.0) = None;
            }
        }
        *lock(&self.0) = Some(Instant::now());
        End(self)
    }
    pub fn longer_than(&self, time: Duration) -> bool {
        lock(&self.0).is_some_and(|since| since.elapsed() > time)
    }
}

/// A pause shorter than this does not end a span.
const PAUSE_MS: i64 = 10_000;

/// The times one thing went on. Only the last one can still grow.
#[derive(Default)]
struct Times(Vec<(i64, i64)>, bool);

impl Times {
    fn add(&mut self, at: i64) {
        match self.0.last_mut() {
            Some((start, end)) if at >= *start && at - *end <= PAUSE_MS => *end = at.max(*end),
            _ => self.0.push((at, at)),
        }
        self.1 = true;
    }
    /// What has changed since the last call.
    fn take(&mut self) -> Vec<(i64, i64)> {
        if !std::mem::take(&mut self.1) {
            return Vec::new();
        }
        let all = self.0.clone();
        self.0.drain(..self.0.len().saturating_sub(1));
        all
    }
}

pub struct CameraState {
    pub name: String,
    status: Mutex<DetectStatus>,
    /// An object is being followed, so pictures count even without motion.
    follow: AtomicBool,
    pub busy: Busy,
    /// When somebody looked, and when something moved.
    times: Mutex<[Times; 2]>,
}

impl CameraState {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            status: Mutex::default(),
            follow: AtomicBool::new(false),
            busy: Busy::default(),
            times: Mutex::default(),
        }
    }
    /// A picture taken at this time was looked at.
    pub fn watched(&self, at: i64, motion: bool) {
        let [watched, moved] = &mut *lock(&self.times);
        watched.add(at);
        if motion {
            moved.add(at);
        }
    }
    /// What has to be stored since the last call.
    pub fn spans(&self) -> Vec<Span> {
        let mut spans = Vec::new();
        for (times, motion) in lock(&self.times).iter_mut().zip([false, true]) {
            spans.extend(times.take().into_iter().map(|(start_ms, end_ms)| Span {
                camera: self.name.clone(),
                motion,
                start_ms,
                end_ms,
            }));
        }
        spans
    }
    pub fn update(&self, change: impl FnOnce(&mut DetectStatus)) {
        change(&mut lock(&self.status));
    }
    pub fn get(&self) -> DetectStatus {
        lock(&self.status).clone()
    }
    pub fn follow(&self, yes: bool) {
        self.follow.store(yes, Ordering::Relaxed);
    }
    pub fn follows(&self) -> bool {
        self.follow.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub struct State {
    pub analyzer: Mutex<AnalyzerStatus>,
    pub cameras: Vec<std::sync::Arc<CameraState>>,
    /// How long events are kept. Can change at any time.
    pub keep_days: Mutex<f64>,
    /// Of the thread with the model.
    pub busy: Busy,
}

impl State {
    pub fn stuck(&self, time: Duration) -> bool {
        self.busy.longer_than(time) || self.cameras.iter().any(|c| c.busy.longer_than(time))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_joined_and_told_once() {
        let camera = CameraState::new("gate");
        for at in [0, 200, 400, 9_000, 30_000, 30_200] {
            camera.watched(at, at == 400 || at > 20_000);
        }
        let spans = || -> Vec<_> {
            let spans = camera.spans().into_iter();
            spans.map(|s| (s.motion, s.start_ms, s.end_ms)).collect()
        };
        let watched = [(false, 0, 9_000), (false, 30_000, 30_200)];
        let moved = [(true, 400, 400), (true, 30_000, 30_200)];
        assert_eq!(spans(), [watched, moved].concat());
        assert!(spans().is_empty());
        camera.watched(30_400, false);
        assert_eq!(spans(), [(false, 30_000, 30_400)]);
        // The clock was set back.
        camera.watched(100, false);
        assert_eq!(spans(), [(false, 30_000, 30_400), (false, 100, 100)]);
    }

    #[test]
    fn a_thread_that_does_not_return_is_noticed() {
        let state = State {
            cameras: vec![std::sync::Arc::new(CameraState::new("gate"))],
            ..State::default()
        };
        let limit = Duration::from_millis(5);
        {
            let _busy = state.cameras[0].busy.start();
            assert!(!state.stuck(Duration::from_secs(60)));
            std::thread::sleep(2 * limit);
            assert!(state.stuck(limit));
        }
        assert!(!state.stuck(limit));
    }
}
