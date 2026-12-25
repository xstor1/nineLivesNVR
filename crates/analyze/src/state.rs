//! Counters and problems shared by the threads of the analysis.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use events::{AnalyzerStatus, DetectStatus, Movement, PART_MS, Places, Span};

use crate::queue::lock;
use crate::thumbnail::Raw;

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

/// Where something moved, in parts of ten seconds. Only the last can still grow.
#[derive(Default)]
struct Moved(Vec<(i64, Places)>, bool);

/// Parts that wait to be stored. Usually it is one or two.
const MOST_PARTS: usize = 100;

impl Moved {
    fn add(&mut self, at: i64, places: &Places) {
        let full = self.0.len() >= MOST_PARTS;
        match self.0.last_mut() {
            Some((start, known)) if (*start..*start + PART_MS).contains(&at) => known.join(places),
            // Only a clock that jumps all the time could do this.
            _ if full => return,
            _ => self.0.push((at, *places)),
        }
        self.1 = true;
    }
    /// What has changed since the last call.
    fn take(&mut self) -> Vec<(i64, Places)> {
        if !std::mem::take(&mut self.1) {
            return Vec::new();
        }
        let all = self.0.clone();
        self.0.drain(..self.0.len().saturating_sub(1));
        all
    }
}

const MOST_ASKED: usize = 4;

pub struct CameraState {
    pub name: String,
    status: Mutex<DetectStatus>,
    /// An object is being followed, so pictures count even without motion.
    follow: AtomicBool,
    pub busy: Busy,
    /// When somebody looked, and when something moved.
    times: Mutex<[Times; 2]>,
    movement: Mutex<Moved>,
    /// Somebody waits for the next picture.
    asked: Mutex<Vec<SyncSender<Raw>>>,
    /// Somebody says that the camera shows what it should.
    right: AtomicBool,
}

impl CameraState {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            status: Mutex::default(),
            follow: AtomicBool::new(false),
            busy: Busy::default(),
            times: Mutex::default(),
            movement: Mutex::default(),
            asked: Mutex::default(),
            right: AtomicBool::new(false),
        }
    }
    /// Where the next picture will come.
    pub fn ask(&self) -> Receiver<Raw> {
        let (there, here) = sync_channel(1);
        let mut asked = lock(&self.asked);
        // Those that gave up are still among them until the next picture.
        if asked.len() >= MOST_ASKED {
            asked.remove(0);
        }
        asked.push(there);
        here
    }
    /// Who waits for a picture. Each question is told once.
    pub fn asked(&self) -> Vec<SyncSender<Raw>> {
        std::mem::take(&mut lock(&self.asked))
    }
    pub fn accept_view(&self) {
        self.right.store(true, Ordering::Relaxed);
    }
    /// Whether somebody has said so. It holds until a picture was learnt.
    pub fn view_is_right(&self) -> bool {
        self.right.load(Ordering::Relaxed)
    }
    pub fn view_learnt(&self) {
        self.right.store(false, Ordering::Relaxed);
    }
    /// A picture taken at this time was looked at.
    pub fn watched(&self, at: i64, motion: bool) {
        let [watched, moved] = &mut *lock(&self.times);
        watched.add(at);
        if motion {
            moved.add(at);
        }
    }
    /// Something moved at these places, if there are any.
    pub fn moved(&self, at: i64, places: Places) {
        if !places.is_empty() {
            lock(&self.movement).add(at, &places);
        }
    }
    /// What has to be stored since the last call.
    pub fn movement(&self) -> impl Iterator<Item = Movement> {
        let parts = lock(&self.movement).take().into_iter();
        parts.map(|(time_ms, places)| Movement {
            camera: self.name.clone(),
            time_ms,
            places,
        })
    }
    /// The same for when it was.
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
    fn places_are_collected_for_ten_seconds() {
        let camera = CameraState::new("gate");
        let place = |x| {
            let mut places = Places::default();
            places.add(&events::Area {
                x,
                y: 0.5,
                w: 0.1,
                h: 0.1,
            });
            places
        };
        let mut both = place(0.1);
        both.join(&place(0.5));
        camera.moved(1_000, place(0.1));
        camera.moved(5_000, Places::default());
        let stored = || -> Vec<_> { camera.movement().map(|m| (m.time_ms, m.places)).collect() };
        assert_eq!(stored(), [(1_000, place(0.1))]);
        assert!(stored().is_empty());
        // It goes on, and then something new begins.
        camera.moved(10_999, place(0.5));
        camera.moved(11_000, place(0.8));
        assert_eq!(stored(), [(1_000, both), (11_000, place(0.8))]);
        // A clock that jumps back and forth does not fill the memory.
        for i in 0..1_000 {
            camera.moved(if i % 2 == 0 { 50_000 } else { 20_000 }, place(0.1));
        }
        assert_eq!(stored().len(), MOST_PARTS);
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
