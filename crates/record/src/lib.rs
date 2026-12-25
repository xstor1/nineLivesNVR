//! Receives cameras and writes them to disk.
//!
//! Every camera has a task that receives and a thread that writes, with a
//! limited queue in between. Further threads commit the index, sync files, free
//! space and repair the index after a crash. None of them can stop the writing.

mod camera;
mod cameras;
mod disk;
mod place;
mod rules;
mod shared;
mod sound;
mod writer;

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use config::{Config, Problems, Watch};
use index::{Index, RecorderStatus, Segment, State};
use receive::now_ms;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;
use tracing::{error, info, warn};

use crate::cameras::Cameras;
use crate::disk::Retention;
use crate::rules::Rules;
use crate::shared::{Shared, lock};

const COMMIT_EVERY: Duration = Duration::from_secs(1);
const SYNC_EVERY: Duration = Duration::from_secs(5);
/// So much of what a camera may keep in memory is worth a warning.
const NEARLY_FULL: f64 = 0.5;
/// A disk that came back is seen only by a process that starts anew.
const UNWRITTEN_MAX: Duration = Duration::from_secs(300);
/// Rebuilding the index again and again would only wear out a broken disk.
const RENEW_EVERY: Duration = Duration::from_secs(600);
const REPAIR_AGAIN: Duration = Duration::from_secs(6 * 3600);
/// How often an index that could not be opened is tried again.
const OPEN_AGAIN: Duration = Duration::from_secs(10);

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

/// Two recorders on the same files would destroy each other's work. If there can be
/// no lock at all, that is no reason to lose video.
fn claim(dir: &Path, name: &str) -> Result<Option<File>> {
    let path = dir.join(name);
    let file = File::create(&path).and_then(|file| match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    });
    match file {
        Ok(None) => bail!("another recorder already uses {}", dir.display()),
        Ok(file) => Ok(file),
        Err(e) => {
            warn!("cannot lock {}: {e}", path.display());
            Ok(None)
        }
    }
}

/// How many cameras are being recorded and how many there are, as the recorder has
/// said it. An error if it has said nothing since that time.
pub fn recording(config: &Config, since_ms: i64) -> Result<(usize, usize)> {
    let path = config.storage.recorder_db();
    let index =
        Index::open_read_only(&path).with_context(|| format!("cannot open {}", path.display()))?;
    let alive = index
        .recorder_status()?
        .is_some_and(|s| s.heartbeat_ms >= since_ms);
    ensure!(alive, "the recorder does not run");
    let mut now = 0;
    for camera in config.cameras.iter() {
        let status = index.camera_status(&camera.name)?;
        // Pictures that arrive but cannot be written are no recording.
        let good = |s: index::CameraStatus| s.state == State::Recording && s.error.is_none();
        now += usize::from(status.is_some_and(good));
    }
    Ok((now, config.cameras.len()))
}

/// Records until SIGTERM or SIGINT. Returns an error if something essential
/// broke; the process is then expected to be started again. `problems` are those
/// of the files, if they are not what is used.
pub async fn run(config: Config, mut watch: Watch, problems: Option<Problems>) -> Result<()> {
    let root = &config.storage.recordings;
    ensure!(
        root.is_dir(),
        "{} does not exist; is the recording disk mounted?",
        root.display()
    );
    // Without a place for the data there is no index, but there can be video.
    if let Err(e) = std::fs::create_dir_all(&config.storage.data) {
        warn!("cannot create {}: {e}", config.storage.data.display());
    }
    place::check(root, &config.storage.data)?;
    let locks = (
        claim(&config.storage.data, "recorder.lock")?,
        claim(root, ".recorder.lock")?,
    );

    let index_path = config.storage.recorder_db();
    // Upgrading it may take minutes, and cameras do not wait for that.
    let later = Index::is_of_an_older_version(&index_path);
    let opened = (!later).then(|| disk::open_index(&index_path, root));
    let (index, suspects) = match opened {
        Some(Ok((index, suspects))) => (Some(index), Some(suspects)),
        // Said by the thread that tries it again.
        Some(Err(_)) | None => (None, None),
    };
    let newest_ms = newest(index.as_ref(), &index_path);
    let shared = Arc::new(
        Shared::new(root, Rules::new(&config))
            .with_context(|| format!("cannot use {}", root.display()))?,
    );
    if suspects.as_ref().is_none_or(Vec::is_empty) {
        shared.compare_anew();
    }

    let tell = |shared: &Shared, problems: &Problems| {
        error!("the settings stay as they were, {problems}");
        *lock(&shared.settings_error) = Some(format!("the new settings do not count: {problems}"));
    };
    if let Some(problems) = &problems {
        tell(&shared, problems);
    }

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut cameras = Cameras::new(shared.clone(), config.cameras);
    cameras.adjust()?;

    // Helpers end only when asked to; these three must always run.
    let keep_index = {
        let shared = shared.clone();
        let index_path = index_path.clone();
        thread("index", move || commit_loop(&shared, index, &index_path))?
    };
    let syncing = {
        let shared = shared.clone();
        thread("sync", move || sync_loop(&shared))?
    };
    let retention = Retention::new(shared.clone(), newest_ms);
    let retention = thread("retention", move || retention.run())?;
    let mut helpers = vec![retention, syncing];
    if let Some(suspects) = suspects {
        let shared = shared.clone();
        let repair = thread("repair", move || repair(&shared, &index_path, &suspects))?;
        helpers.push(repair);
    }

    let mut check = tokio::time::interval(Duration::from_secs(2));
    let result = loop {
        tokio::select! {
            _ = terminate.recv() => break Ok(()),
            _ = interrupt.recv() => break Ok(()),
            e = cameras.fails() => break Err(e),
            _ = check.tick() => {
                if helpers[..2].iter().chain([&keep_index]).any(JoinHandle::is_finished) {
                    break Err(anyhow::anyhow!("a thread of the recorder died"));
                }
                if shared.unwritten().is_some_and(|t| t > UNWRITTEN_MAX) {
                    break Err(anyhow::anyhow!("nothing can be written any more, starting anew"));
                }
                match watch.changed() {
                    Some(Ok(mut new)) => {
                        // These need a start, what runs goes on where it is.
                        new.storage.recordings.clone_from(&config.storage.recordings);
                        new.storage.data.clone_from(&config.storage.data);
                        *lock(&shared.settings_error) = None;
                        *lock(&shared.rules) = Arc::new(Rules::new(&new));
                        cameras.want(new.cameras);
                    }
                    // What runs is worth more than what somebody just broke.
                    Some(Err(e)) => tell(&shared, &e),
                    None => {}
                }
                if let Err(e) = cameras.adjust() {
                    break Err(e);
                }
                // A camera with a new address should not miss more than it has to.
                if cameras.changing() {
                    check.reset_after(Duration::from_millis(50));
                }
            }
        }
    };

    info!("finishing the open segments");
    shared.stop();
    // Dropping the receivers closes the queues; writers then finish their files.
    let writers = cameras.stop().await;
    let finish = tokio::task::spawn_blocking(move || {
        let writers_ok = writers.into_iter().all(|w| w.join().is_ok());
        for t in helpers {
            let _ = t.join();
        }
        writers_ok
    });
    let writers_ok = tokio::time::timeout(Duration::from_secs(25), finish).await;
    // The index thread ends with a last commit, after all writers.
    lock(&shared.open_files).clear();
    shared.finish_index();
    let last_commit = tokio::task::spawn_blocking(move || keep_index.join());
    let _ = tokio::time::timeout(Duration::from_secs(3), last_commit).await;
    drop(locks);
    match writers_ok {
        Ok(Ok(true)) => result,
        _ => bail!("some video could not be written before the end"),
    }
}

/// When the latest recording ended, by which a wrong clock is noticed before
/// anything is deleted. Known also while the index still waits for its upgrade.
fn newest(index: Option<&Index>, path: &Path) -> Option<i64> {
    let as_it_was = match index {
        Some(_) => None,
        None => Index::open_read_only(path).ok(),
    };
    let index = index.or(as_it_was.as_ref())?;
    disk::newest_before(index, now_ms()).unwrap_or_default()
}

/// Commits changes of segments and the status. Never blocks the writers.
fn commit_loop(shared: &Arc<Shared>, mut opened: Option<Index>, path: &Path) {
    let started_ms = now_ms();
    let mut renewed: Option<Instant> = None;
    let mut tried: Option<Instant> = None;
    loop {
        // Read before the last commit, so that nothing can be missed.
        let last = shared.index_may_finish();
        if opened.is_none() && (last || tried.is_none_or(|t| t.elapsed() > OPEN_AGAIN)) {
            tried = Some(Instant::now());
            match open_late(shared, path) {
                Ok(index) => opened = Some(index),
                Err(e) => index_fails(shared, format!("cannot open the index: {e:#}")),
            }
        }
        let Some(index) = &mut opened else {
            shared.limit_changes();
            if last {
                return;
            }
            std::thread::sleep(COMMIT_EVERY);
            continue;
        };
        let changes = shared.take_changes();
        let result = index.remove(&changes.gone);
        let result = result.and_then(|()| index.save(&changes.saved));
        let result = result.and_then(|()| {
            let recorder = RecorderStatus {
                started_ms,
                heartbeat_ms: now_ms(),
                free_bytes: disk::space(&shared.root).map_or(0, |s| s.free),
                error: lock(&shared.disk_error)
                    .clone()
                    .or_else(|| lock(&shared.index_error).clone())
                    .or_else(|| lock(&shared.settings_error).clone()),
                process: machine::Process::own(),
            };
            let cameras: Vec<_> = lock(&shared.cameras)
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
                if shared.has_forgotten()
                    && let Err(e) = compare_again(shared, path, Vec::new())
                {
                    error!("cannot compare the index with the disk: {e:#}");
                }
            }
            Err(e) => {
                shared.return_changes(changes);
                shared.limit_changes();
                index_fails(shared, format!("cannot save the index: {e}"));
                shared.report_index(&e.into());
            }
        }
        if renewed.is_none_or(|t| t.elapsed() > RENEW_EVERY) && shared.index_was_damaged() {
            renewed = Some(Instant::now());
            if let Err(e) = renew(shared, index, path) {
                error!("cannot rebuild the index: {e:#}");
            }
        }
        if last {
            return;
        }
        std::thread::sleep(COMMIT_EVERY);
    }
}

fn index_fails(shared: &Shared, text: String) {
    let mut shown = lock(&shared.index_error);
    if shown.as_ref() != Some(&text) {
        error!("{text}; recording continues");
    }
    *shown = Some(text);
}

/// Opens an index that could not be used at the start.
fn open_late(shared: &Arc<Shared>, path: &Path) -> Result<Index> {
    let (index, suspects) = disk::open_index(path, &shared.root)?;
    compare_again(shared, path, suspects)?;
    Ok(index)
}

/// Fills the index with what it does not know, while recording goes on.
fn compare_again(shared: &Arc<Shared>, path: &Path, suspects: Vec<Segment>) -> Result<()> {
    // The comparison finds what was forgotten until now.
    shared.has_forgotten();
    let comparison = shared.compare_anew();
    let (helper, path) = (shared.clone(), path.to_owned());
    let begun = thread("repair", move || repair(&helper, &path, &suspects));
    if begun.is_err() {
        // Nobody compares it now, and a disk without space is worse.
        shared.compared(comparison);
    }
    begun.map(drop)
}

/// Replaces a damaged index while recording goes on. It fills again on a thread
/// of its own, because what is recorded now has to be saved meanwhile.
fn renew(shared: &Arc<Shared>, index: &mut Index, path: &Path) -> Result<()> {
    error!("the index is damaged and will be rebuilt from the recordings");
    disk::put_aside(path)?;
    // What a thread says that still has the old one open does not count any more.
    let comparison = shared.compare_anew();
    let mut begin = || {
        *index = Index::open(path)?;
        let (shared, path): (_, PathBuf) = (shared.clone(), path.to_owned());
        thread("repair", move || repair(&shared, &path, &[]))?;
        Ok(())
    };
    let begun = begin();
    if begun.is_err() {
        // Nobody compares it now, and a disk without space is worse.
        shared.compared(comparison);
    }
    begun
}

/// Compares the index with the disk, again after a while if something could not
/// be read.
fn repair(shared: &Shared, path: &Path, suspects: &[Segment]) {
    loop {
        // Before it is opened, so that this never counts for a newer one.
        let comparison = shared.comparison();
        let result = Index::open(path)
            .map_err(anyhow::Error::from)
            .and_then(|mut index| disk::reconcile(shared, comparison, &mut index, suspects));
        // Even if it failed: a disk without space is worse than a wrong order.
        shared.compared(comparison);
        match result {
            Ok(0) => return,
            Ok(unread) => warn!("{unread} recordings could not be read"),
            Err(e) => {
                error!("cannot compare the index with the disk: {e:#}");
                if disk::is_damage(&e) {
                    // Whoever rebuilds it compares it again.
                    return shared.report_index(&e);
                }
            }
        }
        let start = Instant::now();
        while start.elapsed() < REPAIR_AGAIN {
            if shared.stopping() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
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
        let files = shared.to_sync();
        let started = Instant::now();
        for file in files {
            if let Err(e) = file.sync_data() {
                warn!("cannot sync a segment: {e}");
            }
        }
        let took = started.elapsed().as_secs_f64();
        // A disk that pauses is no harm as long as the pictures can wait.
        let fullest = lock(&shared.cameras)
            .iter()
            .map(|c| c.take_fullest())
            .fold(0.0, f64::max);
        if took > SYNC_EVERY.as_secs_f64() || fullest >= NEARLY_FULL {
            warn!(
                "the disk is slow, syncing took {took:.1} s and the buffer was {:.0} % full",
                fullest * 100.0
            );
        }
        next = Instant::now() + SYNC_EVERY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    #[test]
    fn a_damaged_index_is_replaced_while_recording() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rec");
        std::fs::create_dir(&root).unwrap();
        let shared = Arc::new(Shared::plain(&root));
        let path = dir.path().join("recorder.db");
        let mut index = Index::open(&path).unwrap();
        // Another process still reads the old one when it is replaced.
        let reader = Index::open(&path).unwrap();
        reader.total_bytes().unwrap();
        let segment = |start_ms| Segment {
            camera: "a".into(),
            start_ms,
            bytes: 5,
            ..Segment::default()
        };
        index.save([&segment(1)]).unwrap();
        renew(&shared, &mut index, &path).unwrap();
        index.save([&segment(2)]).unwrap();
        drop(reader);
        index.save([&segment(3)]).unwrap();
        let fresh = Index::open_read_only(&path).unwrap();
        // Unfinished ones, so the comparison with the disk may remove them.
        assert!(fresh.get("a", 1).unwrap().is_none());
        assert!(dir.path().join("recorder.db.damaged").exists());
        drop(index);
        Index::open(&path).unwrap().total_bytes().unwrap();
    }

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

    /// Settings with this directory for the data, and a camera that is not there.
    fn settings(dir: &Path, data: &str) -> (Config, Watch) {
        let root = dir.join("rec");
        for made in [&root, &dir.join(data)] {
            std::fs::create_dir_all(made).unwrap();
        }
        let text = format!(
            "[storage]\nrecordings='{}'\ndata='{}'\n\
             [[camera]]\nname='a'\nmain='rtsp://127.0.0.1:1/'",
            root.display(),
            dir.join(data).display()
        );
        let file = dir.join(format!("{data}.toml"));
        std::fs::write(&file, text).unwrap();
        Watch::start(&file).unwrap()
    }

    #[tokio::test]
    async fn recording_begins_without_an_index_and_gets_one_later() {
        let dir = tempfile::tempdir().unwrap();
        let (config, watch) = settings(dir.path(), "data");
        // Neither missing nor damaged, but nothing that can be opened.
        let path = config.storage.recorder_db();
        std::fs::create_dir(&path).unwrap();
        let check = async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            std::fs::remove_dir(&path).unwrap();
            let started = Instant::now();
            loop {
                let status = Index::open_read_only(&path).and_then(|i| i.recorder_status());
                if let Ok(Some(status)) = status {
                    return status;
                }
                assert!(started.elapsed() < Duration::from_secs(30), "no index");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::select! {
            ended = run(config, watch, None) => panic!("it ended: {ended:?}"),
            status = check => assert!(status.heartbeat_ms > 0),
        }
    }

    #[test]
    fn the_latest_recording_is_known_before_the_index_is_upgraded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recorder.db");
        assert_eq!(newest(None, &path), None);
        let mut index = Index::open(&path).unwrap();
        let end = now_ms() - 60_000;
        index
            .save(&[Segment {
                camera: "a".into(),
                start_ms: end - 10_000,
                duration_ms: 10_000,
                done: true,
                ..Segment::default()
            }])
            .unwrap();
        assert_eq!(newest(Some(&index), &path), Some(end));
        drop(index);
        assert_eq!(newest(None, &path), Some(end));
    }

    #[test]
    fn tells_how_many_cameras_are_recorded_if_the_recorder_is_alive() {
        let dir = tempfile::tempdir().unwrap();
        let (mut config, _watch) = settings(dir.path(), "data");
        assert!(recording(&config, 0).is_err(), "it has never run");
        let recorder = RecorderStatus {
            heartbeat_ms: 5000,
            ..RecorderStatus::default()
        };
        let camera = |state| index::CameraStatus {
            state,
            ..index::CameraStatus::default()
        };
        let [mut second, mut third] = [(); 2].map(|()| config.cameras[0].clone());
        (second.name, third.name) = ("b".into(), "c".into());
        config.cameras = [config.cameras[0].clone(), second, third].into();
        let unwritten = index::CameraStatus {
            error: Some("cannot write the recording: the disk is full".into()),
            ..camera(State::Recording)
        };
        let cameras = [
            ("a".into(), camera(State::Recording)),
            ("b".into(), camera(State::Waiting)),
            ("c".into(), unwritten),
        ];
        let mut index = Index::open(&config.storage.recorder_db()).unwrap();
        index.save_status(&recorder, &cameras).unwrap();
        assert_eq!(recording(&config, 5000).unwrap(), (1, 3));
        // What it said before it was started anew does not count.
        assert!(recording(&config, 5001).is_err());
    }

    #[tokio::test]
    async fn two_recorders_do_not_share_the_recordings() {
        let dir = tempfile::tempdir().unwrap();
        let (config, watch) = settings(dir.path(), "one");
        let second = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let (config, watch) = settings(dir.path(), "two");
            tokio::time::timeout(Duration::from_secs(5), run(config, watch, None)).await
        };
        tokio::select! {
            ended = run(config, watch, None) => panic!("it ended: {ended:?}"),
            second = second => {
                let refused = second.expect("it runs").unwrap_err().to_string();
                assert!(refused.contains("another recorder"), "{refused}");
            }
        }
    }
}
