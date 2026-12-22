//! Counters and problems shared by the threads of the analysis.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use events::{AnalyzerStatus, DetectStatus};

use crate::queue::lock;

pub struct CameraState {
    pub name: String,
    status: Mutex<DetectStatus>,
    /// An object is being followed, so pictures count even without motion.
    follow: AtomicBool,
}

impl CameraState {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            status: Mutex::default(),
            follow: AtomicBool::new(false),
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
}
