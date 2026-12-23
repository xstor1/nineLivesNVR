//! Receives cameras and writes them to disk.
//!
//! Every camera has a task that receives and a thread that writes, with a
//! limited queue in between. Further threads commit the index, sync files, free
//! space and repair the index after a crash. None of them can stop the writing.

mod camera;
mod disk;
mod shared;
mod writer;

use std::fs::File;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use config::{Config, Transport};
use index::{Index, RecorderStatus};
use receive::now_ms;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::task::JoinSet;
use tracing::{error, info, warn};

use crate::camera::{QUEUE_FRAMES, QUEUE_KB, Recording};
use crate::disk::Retention;
use crate::shared::{CameraState, Shared, lock};
use crate::writer::Writer;

const COMMIT_EVERY: Duration = Duration::from_secs(1);
const SYNC_EVERY: Duration = Duration::from_secs(5);

fn thread(name: &str, run: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.chars().take(15).collect())
        .spawn(run)
        .with_context(|| format!("cannot start thread {name}"))
}

/// Runs a task on a thread of its own until the returned future is dropped.
///
/// The kernel keeps only some 10 ms of a 4K stream received over UDP and drops
/// the rest, so such a camera cannot wait until others have been served.
fn on_own_thread(
    name: &str,
    task: impl Future<Output = ()> + Send + 'static,
) -> Result<impl Future<Output = ()> + Send + 'static> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (keep, dropped) = oneshot::channel::<()>();
    let (running, ended) = oneshot::channel::<()>();
    thread(&format!("udp {name}"), move || {
        let _running = running;
        runtime.block_on(async {
            tokio::select! {
                () = task => {}
                _ = dropped => {}
            }
        });
    })?;
    Ok(async move {
        let _keep = keep;
        let _ = ended.await;
    })
}

/// Records until SIGTERM or SIGINT. Returns an error if something essential
/// broke; the process is then expected to be started again.
pub async fn run(config: Config) -> Result<()> {
    let root = &config.storage.recordings;
    ensure!(
        root.is_dir(),
        "{} does not exist; is the recording disk mounted?",
        root.display()
    );
    std::fs::create_dir_all(&config.storage.data)
        .with_context(|| format!("cannot create {}", config.storage.data.display()))?;
    // Two recorders on the same files would destroy each other's work.
    let lock_file = File::create(config.storage.data.join("recorder.lock"))
        .context("cannot create the lock file")?;
    ensure!(
        lock_file.try_lock().is_ok(),
        "another recorder already uses {}",
        config.storage.data.display()
    );

    let index_path = config.storage.recorder_db();
    let mut index = disk::open_index(&index_path)?;
    let suspects = disk::suspects(&index, root)?;
    let states: Vec<_> = config
        .cameras
        .iter()
        .map(|c| Arc::new(CameraState::new(&c.name)))
        .collect();
    let shared = Arc::new(
        Shared::new(root, states.clone())
            .with_context(|| format!("cannot use {}", root.display()))?,
    );

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut receivers = JoinSet::new();
    let mut writers = Vec::new();
    for (camera, state) in config.cameras.iter().zip(&states) {
        let (queue, incoming) = mpsc::channel(QUEUE_FRAMES);
        let writer = Writer::new(shared.clone(), state.clone());
        writers.push(thread(&camera.name, move || writer.run(incoming))?);
        let receiver = Recording {
            camera: camera.clone(),
            state: state.clone(),
            queue,
            space: Arc::new(Semaphore::new(QUEUE_KB)),
            keyframes: 0,
        };
        match camera.main.transport {
            Transport::Tcp => receivers.spawn(receiver.run()),
            Transport::Udp => receivers.spawn(on_own_thread(&camera.name, receiver.run())?),
        };
    }
    info!("recording {} cameras", config.cameras.len());

    // Helpers end only when asked to; these three must always run.
    let keep_index = {
        let shared = shared.clone();
        let index_path = index_path.clone();
        thread("index", move || {
            commit_loop(&shared, &mut index, &index_path)
        })?
    };
    let syncing = {
        let shared = shared.clone();
        thread("sync", move || sync_loop(&shared))?
    };
    let retention = Retention::new(shared.clone(), config.clone());
    let retention = thread("retention", move || retention.run())?;
    let repair = {
        let shared = shared.clone();
        thread("repair", move || {
            let result = Index::open(&index_path)
                .map_err(anyhow::Error::from)
                .and_then(|mut index| disk::reconcile(&shared, &mut index, &suspects));
            if let Err(e) = result {
                error!("cannot compare the index with the disk: {e:#}");
            }
        })?
    };

    let mut check = tokio::time::interval(Duration::from_secs(2));
    let result = loop {
        tokio::select! {
            _ = terminate.recv() => break Ok(()),
            _ = interrupt.recv() => break Ok(()),
            ended = receivers.join_next() => {
                break Err(anyhow::anyhow!("receiving stopped unexpectedly: {ended:?}"));
            }
            _ = check.tick() => {
                let dead = writers.iter().any(JoinHandle::is_finished)
                    || [&keep_index, &syncing, &retention].iter().any(|t| t.is_finished());
                if dead {
                    break Err(anyhow::anyhow!("a thread of the recorder died"));
                }
            }
        }
    };

    info!("finishing the open segments");
    shared.stop();
    // Dropping the receivers closes the queues; writers then finish their files.
    receivers.shutdown().await;
    let finish = tokio::task::spawn_blocking(move || {
        let writers_ok = writers.into_iter().all(|w| w.join().is_ok());
        for t in [retention, repair, syncing] {
            let _ = t.join();
        }
        writers_ok
    });
    let writers_ok = tokio::time::timeout(Duration::from_secs(25), finish).await;
    // The index thread ends with a last commit, after all writers.
    lock(&shared.open_files).clear();
    shared.finish_index();
    let _ = tokio::task::spawn_blocking(move || keep_index.join()).await;
    drop(lock_file);
    match writers_ok {
        Ok(Ok(true)) => result,
        _ => bail!("some video could not be written before the end"),
    }
}

/// Commits changes of segments and the status. Never blocks the writers.
fn commit_loop(shared: &Shared, index: &mut Index, path: &std::path::Path) {
    let started_ms = now_ms();
    loop {
        // Read before the last commit, so that nothing can be missed.
        let last = shared.index_may_finish();
        let changes = shared.take_changes();
        let result = index.remove(&changes.gone);
        let result = result.and_then(|()| index.save(&changes.saved));
        let result = result.and_then(|()| {
            let recorder = RecorderStatus {
                started_ms,
                heartbeat_ms: now_ms(),
                free_bytes: disk::free_bytes(&shared.root).unwrap_or(0),
                error: lock(&shared.disk_error)
                    .clone()
                    .or_else(|| lock(&shared.index_error).clone()),
                process: machine::Process::own(),
            };
            let cameras: Vec<_> = shared
                .cameras
                .iter()
                .map(|c| (c.name.clone(), c.get()))
                .collect();
            index.save_status(&recorder, &cameras)
        });
        match result {
            Ok(()) => {
                let done = changes.saved.iter().filter(|s| s.done);
                for s in done.chain(&changes.gone) {
                    shared.disown(&s.path(&shared.root));
                }
                *lock(&shared.index_error) = None;
            }
            Err(e) => {
                shared.return_changes(changes);
                let text = format!("cannot save the index: {e}");
                let mut shown = lock(&shared.index_error);
                if shown.as_ref() != Some(&text) {
                    error!("{text}; recording continues");
                }
                *shown = Some(text);
                drop(shown);
                if Index::is_corrupt(&e) {
                    renew(shared, index, path);
                }
            }
        }
        if last {
            return;
        }
        std::thread::sleep(COMMIT_EVERY);
    }
}

/// Replaces a damaged index while recording goes on.
fn renew(shared: &Shared, index: &mut Index, path: &std::path::Path) {
    let result = disk::open_index(path).and_then(|fresh| {
        *index = fresh;
        disk::reconcile(shared, index, &[])
    });
    if let Err(e) = result {
        error!("cannot rebuild the index: {e:#}");
    }
}

/// Limits what a power failure can take. A killed process loses nothing that
/// was written, so this is not needed for crashes.
fn sync_loop(shared: &Shared) {
    let mut next = Instant::now() + SYNC_EVERY;
    while !shared.stopping() {
        if Instant::now() < next {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let files: Vec<_> = lock(&shared.open_files).values().cloned().collect();
        let started = Instant::now();
        for file in files {
            if let Err(e) = file.sync_data() {
                warn!("cannot sync a segment: {e}");
            }
        }
        if started.elapsed() > SYNC_EVERY {
            warn!("the disk is slow, syncing took {:?}", started.elapsed());
        }
        next = Instant::now() + SYNC_EVERY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn own_thread_ends_with_its_future() {
        let (queue, mut incoming) = mpsc::channel::<String>(1);
        let task = on_own_thread("cam", async move {
            let name = std::thread::current().name().unwrap_or_default().to_owned();
            let _ = queue.send(name).await;
            std::future::pending::<()>().await;
        })
        .unwrap();
        assert_eq!(incoming.recv().await.as_deref(), Some("udp cam"));
        // Stopping the recorder relies on this: the queue has to close.
        drop(task);
        let closed = tokio::time::timeout(Duration::from_secs(5), incoming.recv()).await;
        assert_eq!(closed, Ok(None));
    }

    #[tokio::test]
    async fn end_of_own_thread_is_noticed() {
        let task = on_own_thread("cam", async {}).unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(5), task).await;
        assert!(ended.is_ok());
    }
}
