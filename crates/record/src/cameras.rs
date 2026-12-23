//! Starts and stops the recording of single cameras while others go on.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use anyhow::{Result, anyhow, ensure};
use config::{Camera, Stream, Transport};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::{AbortHandle, JoinSet};
use tracing::info;

use crate::camera::{QUEUE_FRAMES, QUEUE_KB, Recording};
use crate::shared::{CameraState, Shared, lock};
use crate::writer::Writer;
use crate::{on_own_thread, thread};

struct Active {
    stream: Stream,
    sound: bool,
    state: Arc<CameraState>,
    receiver: AbortHandle,
    writer: JoinHandle<()>,
}

pub struct Cameras {
    shared: Arc<Shared>,
    wanted: Arc<[Camera]>,
    active: HashMap<String, Active>,
    /// Writers of stopped cameras that still finish their files.
    ending: Vec<(String, JoinHandle<()>)>,
    receivers: JoinSet<()>,
}

impl Cameras {
    pub fn new(shared: Arc<Shared>, wanted: Arc<[Camera]>) -> Self {
        Self {
            shared,
            wanted,
            active: HashMap::new(),
            ending: Vec::new(),
            receivers: JoinSet::new(),
        }
    }

    pub fn want(&mut self, cameras: Arc<[Camera]>) {
        self.wanted = cameras;
    }

    /// Old files are still being finished, so `adjust` has to be called soon.
    pub fn changing(&self) -> bool {
        !self.ending.is_empty()
    }

    /// Makes what runs match what is wanted. A camera with a new address waits
    /// until its old file is finished, so this has to be called regularly.
    pub fn adjust(&mut self) -> Result<()> {
        ensure!(
            !self.active.values().any(|a| a.writer.is_finished()),
            "a thread of the recorder died"
        );
        let mut open = Vec::new();
        for (name, writer) in self.ending.drain(..) {
            if writer.is_finished() {
                writer
                    .join()
                    .map_err(|_| anyhow!("a thread of the recorder died"))?;
            } else {
                open.push((name, writer));
            }
        }
        self.ending = open;

        let wanted = &self.wanted;
        let over = |name: &String, a: &mut Active| {
            !wanted
                .iter()
                .any(|c| c.name == *name && c.main == a.stream && c.sound == a.sound)
        };
        for (name, active) in self.active.extract_if(over) {
            info!(camera = %name, "not recording any more");
            // The queue closes with the receiver, then the writer ends.
            active.receiver.abort();
            self.ending.push((name, active.writer));
        }
        let ending = |name: &str| self.ending.iter().any(|(n, _)| n == name);
        let missing = |c: &&Camera| !self.active.contains_key(&c.name) && !ending(&c.name);
        let missing: Vec<_> = self.wanted.iter().filter(missing).cloned().collect();
        let count = missing.len();
        for camera in missing {
            self.start(camera)?;
        }
        if count > 0 {
            info!("recording {} cameras", self.active.len());
        }

        let known = self.wanted.iter().filter_map(|c| self.active.get(&c.name));
        *lock(&self.shared.cameras) = known.map(|a| a.state.clone()).collect();
        Ok(())
    }

    fn start(&mut self, camera: Camera) -> Result<()> {
        let state = Arc::new(CameraState::new(&camera.name));
        let (queue, incoming) = mpsc::channel(QUEUE_FRAMES);
        let writer = Writer::new(self.shared.clone(), state.clone());
        let writer = thread(&camera.name, move || writer.run(incoming))?;
        let (name, stream) = (camera.name.clone(), camera.main.clone());
        let wants_sound = camera.sound;
        let recording = Recording {
            camera,
            state: state.clone(),
            queue,
            space: Arc::new(Semaphore::new(QUEUE_KB)),
            keyframes: 0,
            broken: 0,
            sound: None,
        };
        let receiver = match stream.transport {
            Transport::Tcp => self.receivers.spawn(recording.run()),
            Transport::Udp => self.receivers.spawn(on_own_thread(&name, recording.run())?),
        };
        let active = Active {
            stream,
            sound: wants_sound,
            state,
            receiver,
            writer,
        };
        self.active.insert(name, active);
        Ok(())
    }

    /// Returns only when receiving stops although nobody asked for it.
    pub async fn fails(&mut self) -> anyhow::Error {
        loop {
            match self.receivers.join_next().await {
                Some(Err(e)) if e.is_cancelled() => {}
                Some(ended) => return anyhow!("receiving stopped unexpectedly: {ended:?}"),
                // Without a camera there is nothing to wait for.
                None => std::future::pending().await,
            }
        }
    }

    /// Ends all receivers and returns the writers, which finish their files.
    pub async fn stop(mut self) -> Vec<JoinHandle<()>> {
        self.receivers.shutdown().await;
        let active = self.active.into_values().map(|a| a.writer);
        active
            .chain(self.ending.into_iter().map(|(_, w)| w))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn cameras(text: &str) -> Arc<[Camera]> {
        let text = format!("[storage]\nrecordings='/r'\ndata='/d'\n{text}");
        config::Config::parse(&text, |_| None).unwrap().cameras
    }

    async fn settle(cameras: &mut Cameras, count: usize) {
        let start = Instant::now();
        cameras.adjust().unwrap();
        while cameras.changing() || cameras.active.len() != count {
            assert!(start.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(10)).await;
            cameras.adjust().unwrap();
        }
    }

    #[tokio::test]
    async fn only_changed_cameras_are_touched() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::plain(dir.path()));
        // Nobody listens there, so both keep trying.
        let a = "[[camera]]\nname='a'\nmain='rtsp://127.0.0.1:9/1'\n";
        let b = "[[camera]]\nname='b'\nmain='rtsp://127.0.0.1:9/1'\n";
        let mut all = Cameras::new(shared.clone(), cameras(&format!("{a}{b}")));
        all.adjust().unwrap();
        let names = || {
            lock(&shared.cameras)
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(), ["a", "b"]);
        let before = all.active["a"].state.clone();
        let untouched = |all: &Cameras| Arc::ptr_eq(&all.active["a"].state, &before);

        // A new title and a new time to keep do not interrupt anything.
        all.want(cameras(&format!("{a}title='A'\nkeep_days=3\n{b}")));
        all.adjust().unwrap();
        assert!(all.ending.is_empty() && untouched(&all));

        // Another address of one camera leaves the other alone.
        let old = all.active["b"].state.clone();
        all.want(cameras(&format!("{a}{}", b.replace("/1", "/2"))));
        all.adjust().unwrap();
        assert_eq!(all.ending.len(), 1);
        settle(&mut all, 2).await;
        assert!(untouched(&all) && !Arc::ptr_eq(&all.active["b"].state, &old));

        // So does its sound, which is not in the address.
        let old = all.active["b"].state.clone();
        let b = b.replace("/1", "/2");
        all.want(cameras(&format!("{a}{b}sound=true\n")));
        all.adjust().unwrap();
        settle(&mut all, 2).await;
        assert!(untouched(&all) && !Arc::ptr_eq(&all.active["b"].state, &old));

        // Stopping what was asked for is no failure.
        let c = "[[camera]]\nname='c'\nmain='rtsp://127.0.0.1:9/1'\ntransport='udp'\n";
        all.want(cameras(&format!("{c}{a}")));
        settle(&mut all, 2).await;
        assert_eq!(names(), ["c", "a"]);
        assert!(untouched(&all));
        let fails = tokio::time::timeout(Duration::from_millis(100), all.fails()).await;
        assert!(fails.is_err());

        all.want(Arc::default());
        settle(&mut all, 0).await;
        assert!(names().is_empty());
        for writer in all.stop().await {
            writer.join().unwrap();
        }
    }
}
