//! Counters and problems shared by the threads of the analysis.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use events::{AnalyzerStatus, DetectStatus};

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

pub struct CameraState {
    pub name: String,
    status: Mutex<DetectStatus>,
    /// An object is being followed, so pictures count even without motion.
    follow: AtomicBool,
    pub busy: Busy,
}

impl CameraState {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            status: Mutex::default(),
            follow: AtomicBool::new(false),
            busy: Busy::default(),
        }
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
