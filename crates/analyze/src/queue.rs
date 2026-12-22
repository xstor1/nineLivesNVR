//! Bounded queues between the steps of the analysis. When something is too
//! slow, pictures are thrown away and counted; nothing ever grows.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A panic elsewhere must not spread: all guarded data stays usable.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a camera sent, on the way to the decoder.
#[derive(Debug, PartialEq, Eq)]
pub enum Item<P> {
    Frame(P),
    /// Frames are missing here, decoding continues with a keyframe.
    Gap,
}

struct Frames<P> {
    items: VecDeque<(Item<P>, usize)>,
    bytes: usize,
    needs_key: bool,
    /// Frames were thrown away and those up to the next keyframe are lost too.
    overflown: bool,
    closed: bool,
}

/// Compressed frames. Because each one depends on the previous ones, a full
/// queue is emptied as a whole and waits for the next keyframe.
pub struct FrameQueue<P> {
    state: Mutex<Frames<P>>,
    changed: Condvar,
    max_frames: usize,
    max_bytes: usize,
}

impl<P> FrameQueue<P> {
    pub fn new(max_frames: usize, max_bytes: usize) -> Self {
        let state = Frames {
            items: VecDeque::new(),
            bytes: 0,
            needs_key: true,
            overflown: false,
            closed: false,
        };
        Self {
            state: Mutex::new(state),
            changed: Condvar::new(),
            max_frames,
            max_bytes,
        }
    }

    /// Returns how many frames were thrown away because the queue was full. A new
    /// connection usually starts between keyframes, which is not a loss.
    pub fn push(&self, frame: P, bytes: usize, key: bool) -> u64 {
        let mut state = lock(&self.state);
        let mut dropped = 0;
        if state.items.len() >= self.max_frames || state.bytes + bytes > self.max_bytes {
            let frames = state.items.iter();
            dropped = frames.filter(|(i, _)| matches!(i, Item::Frame(_))).count() as u64;
            Self::cut(&mut state);
        }
        if state.needs_key && !key {
            return dropped + u64::from(state.overflown);
        }
        state.needs_key = false;
        state.overflown = false;
        state.items.push_back((Item::Frame(frame), bytes));
        state.bytes += bytes;
        self.changed.notify_one();
        dropped
    }

    fn cut(state: &mut Frames<P>) {
        state.items.clear();
        state.bytes = 0;
        state.needs_key = true;
        state.overflown = true;
        state.items.push_back((Item::Gap, 0));
    }

    /// The connection was lost or the decoder failed. What is queued already
    /// is still decoded.
    pub fn interrupt(&self) {
        let mut state = lock(&self.state);
        state.needs_key = true;
        if !matches!(state.items.back(), Some((Item::Gap, _))) {
            state.items.push_back((Item::Gap, 0));
        }
        self.changed.notify_one();
    }

    pub fn close(&self) {
        lock(&self.state).closed = true;
        self.changed.notify_all();
    }

    /// Waits for the next item. `None` after closing.
    pub fn pop(&self) -> Option<Item<P>> {
        let state = lock(&self.state);
        let mut state = self
            .changed
            .wait_while(state, |s| s.items.is_empty() && !s.closed)
            .unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return None;
        }
        let (item, bytes) = state.items.pop_front()?;
        state.bytes -= bytes;
        Some(item)
    }
}

struct Slots<T> {
    slots: Vec<Option<(Instant, T)>>,
    closed: bool,
}

/// The newest picture of each camera, waiting for the model.
pub struct Slate<T> {
    state: Mutex<Slots<T>>,
    changed: Condvar,
}

impl<T> Slate<T> {
    pub fn new(cameras: usize) -> Self {
        let state = Slots {
            slots: (0..cameras).map(|_| None).collect(),
            closed: false,
        };
        Self {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }
    }

    /// Returns the picture that has waited in vain, if there was one. The camera
    /// keeps its place in the line, or one that is fast would never get a turn.
    pub fn put(&self, camera: usize, job: T) -> Option<T> {
        let mut state = lock(&self.state);
        let slot = state.slots.get_mut(camera)?;
        let old = slot.take();
        let since = old.as_ref().map_or_else(Instant::now, |(since, _)| *since);
        *slot = Some((since, job));
        self.changed.notify_one();
        old.map(|(_, job)| job)
    }

    pub fn close(&self) {
        lock(&self.state).closed = true;
        self.changed.notify_all();
    }

    /// Takes at most `most` pictures, those waiting longest first. Fewer are
    /// taken once the first one has waited for `linger`. Empty after closing.
    pub fn take(&self, most: usize, linger: Duration) -> Vec<(usize, T)> {
        let mut state = lock(&self.state);
        loop {
            if state.closed {
                return Vec::new();
            }
            let mut waiting: Vec<(Instant, usize)> = state
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.as_ref().map(|(since, _)| (*since, i)))
                .collect();
            waiting.sort_unstable();
            let first = waiting.first();
            let wait = first.map(|(since, _)| linger.saturating_sub(since.elapsed()));
            if waiting.len() >= most || wait == Some(Duration::ZERO) {
                waiting.truncate(most);
                let slots = &mut state.slots;
                return waiting
                    .into_iter()
                    .filter_map(|(_, i)| Some((i, slots.get_mut(i)?.take()?.1)))
                    .collect();
            }
            state = match wait {
                None => self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(time) => {
                    self.changed
                        .wait_timeout(state, time)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }
}

/// Chooses frames at an even rate, whatever the rate of the camera.
#[derive(Debug)]
pub struct Pace {
    interval: i64,
    due: Option<i64>,
}

impl Pace {
    pub fn new(fps: f32, ticks_per_s: i64) -> Self {
        Self {
            interval: (ticks_per_s as f64 / f64::from(fps)) as i64,
            due: None,
        }
    }

    pub fn wants(&mut self, time: i64) -> bool {
        let due = self.due.unwrap_or(time);
        // Camera clocks tremble; a frame a little early is better than the next.
        if time < due - self.interval / 10 && time > due - 2 * self.interval {
            return false;
        }
        let next = due + self.interval;
        // After a gap or a jump of the clock the rhythm starts again.
        self.due = Some(if (time..=time + 2 * self.interval).contains(&next) {
            next
        } else {
            time + self.interval
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_continues_with_a_keyframe() {
        let queue = FrameQueue::new(3, 100);
        assert_eq!(queue.push(0, 1, false), 0, "a camera starts anywhere");
        assert_eq!(queue.push(1, 1, true), 0);
        assert_eq!(queue.push(2, 1, false) + queue.push(3, 1, false), 0);
        assert_eq!(queue.push(4, 1, false), 4);
        assert_eq!(queue.push(5, 1, false), 1);
        assert_eq!(queue.push(6, 1, true), 0);
        assert_eq!(queue.pop(), Some(Item::Gap));
        assert_eq!(queue.pop(), Some(Item::Frame(6)));
        // The limit of bytes works as well and is not reached for ever.
        assert_eq!(queue.push(7, 90, true) + queue.push(8, 10, false), 0);
        assert_eq!(queue.push(9, 1, true), 2);
        assert_eq!(queue.pop(), Some(Item::Gap));
        assert_eq!(queue.pop(), Some(Item::Frame(9)));
        queue.close();
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn interruptions_keep_what_came_before() {
        let queue = FrameQueue::new(10, 100);
        queue.push(1, 1, true);
        queue.interrupt();
        assert_eq!(queue.push(2, 1, false), 0);
        queue.push(3, 1, true);
        let items: Vec<_> = (0..3).filter_map(|_| queue.pop()).collect();
        assert_eq!(items, [Item::Frame(1), Item::Gap, Item::Frame(3)]);
    }

    #[test]
    fn a_camera_that_keeps_failing_does_not_fill_the_queue() {
        let queue = FrameQueue::<u8>::new(3, 100);
        for _ in 0..100 {
            queue.interrupt();
        }
        assert_eq!(lock(&queue.state).items.len(), 1);
    }

    #[test]
    fn batches_take_the_longest_waiting_first() {
        let slate = Slate::new(4);
        assert_eq!(slate.put(2, "c1"), None);
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(slate.put(0, "a"), None);
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(slate.put(1, "b"), None);
        assert_eq!(slate.take(2, Duration::from_secs(9)), [(2, "c1"), (0, "a")]);
        // The newest picture replaces the one that waits.
        assert_eq!(slate.put(1, "b2"), Some("b"));
        let started = Instant::now();
        assert_eq!(slate.take(2, Duration::from_millis(30)), [(1, "b2")]);
        assert!(started.elapsed() >= Duration::from_millis(25));
        // Being replaced does not move a camera to the end of the line.
        slate.put(3, "d1");
        std::thread::sleep(Duration::from_millis(2));
        slate.put(0, "a");
        slate.put(3, "d2");
        assert_eq!(slate.take(1, Duration::from_secs(9)), [(3, "d2")]);
        slate.close();
        assert!(slate.take(2, Duration::ZERO).is_empty());
    }

    #[test]
    fn the_rate_is_even() {
        let count = |camera_fps: i64, fps: f32| {
            let mut pace = Pace::new(fps, 90_000);
            (0..camera_fps * 10)
                // With a trembling clock.
                .filter(|i| pace.wants(i * 90_000 / camera_fps + i % 3 * 200))
                .count()
        };
        assert_eq!(count(20, 5.0), 50);
        assert_eq!(count(25, 5.0), 50);
        assert!((48..=52).contains(&count(12, 5.0)));
        assert_eq!(count(5, 5.0), 50);
        assert_eq!(count(3, 5.0), 30);
    }

    #[test]
    fn jumps_of_the_clock_do_not_stop_the_rate() {
        let mut pace = Pace::new(5.0, 90_000);
        assert!(pace.wants(1_000_000));
        assert!(!pace.wants(1_004_500));
        assert!(pace.wants(0));
        assert!(!pace.wants(4_500));
        assert!(pace.wants(18_000));
        assert!(pace.wants(90_000_000));
        assert!(!pace.wants(90_004_500));
    }
}
