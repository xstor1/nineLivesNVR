//! Keeps a copy of everything that somebody has set up on the disk with the recordings.
//!
//! If the disk of the system breaks, the recordings are still there, but cameras, zones,
//! people and events would be gone. `install.sh` finds this copy and offers it.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use config::Storage;
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::{DAY_MS, Shared, now_ms};

/// Among the recordings. No camera can be called like this. `install.sh` knows it, and
/// that the settings in it are called `nvr.toml`.
const DIR: &str = ".backup";
const SETTINGS: &str = "nvr.toml";
/// To whom the copy belongs, among the data and beside the copy.
const OWNER: &str = "backup-id";
/// Written when everything else is there.
const COMPLETE: &str = "complete";
/// Beside the copy. Whoever holds it may write one.
const LOCK: &str = ".backup.lock";
/// Small files. They are copied soon after they have changed.
const FILES: [&str; 10] = [
    "cameras.toml",
    "settings.toml",
    "home.json",
    "mode.json",
    "keys.json",
    "passkeys.json",
    "seen.json",
    "daily.json",
    "mqtt.json",
    // Which models were chosen. Written by `install.sh`.
    "models.env",
];
/// The most important first. Copied once a day. With the last one the recorder need not
/// read every recording again.
const DATABASES: [&str; 5] = [
    "known.db",
    "bookmarks.db",
    "copies.db",
    "events.db",
    "recorder.db",
];
/// Nobody writes settings this long.
const LARGEST: u64 = 16 << 20;
const LOOK: Duration = Duration::from_secs(60);
const AGAIN: Duration = Duration::from_secs(3600);
/// Bytes per second. Sixteen cameras with 4K write 15 million.
const SPEED: u64 = 10_000_000;

/// How it goes, for the page.
#[derive(Default)]
pub struct State(Mutex<Progress>);

#[derive(Default, Clone)]
struct Progress {
    on: bool,
    time_ms: Option<i64>,
    error: Option<String>,
    /// It would be lost together with everything else.
    same_disk: bool,
}

impl State {
    fn set(&self, new: Progress) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = new;
    }

    pub fn shown(&self) -> Value {
        let p = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !p.on {
            return Value::Null;
        }
        json!({ "time_ms": p.time_ms, "error": p.error, "same_disk": p.same_disk })
    }
}

/// Runs until the process ends.
pub fn run(app: &Shared) {
    let mut failed: Option<Instant> = None;
    let mut lock = None;
    loop {
        std::thread::sleep(LOOK);
        let storage = &app.config().storage;
        if !storage.backup {
            app.backup.set(Progress::default());
            failed = None;
            continue;
        }
        let rest = failed.is_some_and(|t| t.elapsed() < AGAIN);
        let result = hold(&mut lock, storage)
            .and_then(|()| keep(storage, &app.place.config, now_ms(), !rest));
        let error = match result {
            // What went wrong with the databases still holds.
            Ok(()) if rest => continue,
            Ok(()) => {
                failed = None;
                None
            }
            Err(e) => {
                if !rest {
                    warn!("no copy of the settings beside the recordings: {e}");
                    failed = Some(Instant::now());
                }
                Some(e)
            }
        };
        let device = |path: &Path| fs::metadata(path).map(|m| m.dev()).ok();
        app.backup.set(Progress {
            on: true,
            time_ms: completed(&storage.recordings.join(DIR)),
            error,
            same_disk: device(&storage.recordings) == device(&storage.data),
        });
    }
}

/// When everything was copied the last time.
fn completed(dir: &Path) -> Option<i64> {
    let changed = fs::metadata(dir.join(COMPLETE)).ok()?.modified().ok()?;
    let since = changed.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mut content = Vec::new();
    file.take(LARGEST + 1).read_to_end(&mut content)?;
    if content.len() as u64 > LARGEST {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(Some(content))
}

/// Only its owner may read it. It is there as a whole or not at all.
fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    let part = PathBuf::from(format!("{}.part", path.display()));
    let _ = fs::remove_file(&part);
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(content)?;
    file.sync_all()?;
    fs::rename(&part, path)
}

/// Whether this is the disk that the recorder uses, and not the empty directory on which
/// it should be mounted.
fn is_there(storage: &Storage) -> io::Result<bool> {
    let [known, mark] = storage.disk_marks();
    let known = read(&known)?;
    Ok(known.is_none() || known == read(&mark)?)
}

/// Two installations with the same recordings would put aside the copy of each other for
/// ever and fill the disk. If there can be no lock at all, there is a copy all the same.
fn hold(lock: &mut Option<File>, storage: &Storage) -> Result<(), String> {
    if lock.is_some() || !is_there(storage).unwrap_or(false) {
        return Ok(());
    }
    let Ok(file) = File::create(storage.recordings.join(LOCK)) else {
        return Ok(());
    };
    match file.try_lock() {
        Ok(()) => *lock = Some(file),
        Err(TryLockError::WouldBlock) => {
            return Err("another installation uses the same recordings".into());
        }
        Err(TryLockError::Error(_)) => {}
    }
    Ok(())
}

/// Brings the copy up to date: small files if they have changed, and the databases once a
/// day if `all` is wished.
pub(crate) fn keep(storage: &Storage, settings: &Path, now: i64, all: bool) -> Result<(), String> {
    let said = |what: &str| {
        let what = what.to_owned();
        move |e: io::Error| format!("{what}: {e}")
    };
    if !is_there(storage).map_err(said("the recording disk"))? {
        return Err("the recording disk is not there".into());
    }
    let dir = &storage.recordings.join(DIR);
    let id = belongs(storage, dir, now).map_err(said("cannot prepare the copy"))?;
    let from = |name: &str| storage.data.join(name);
    let mut files = vec![(SETTINGS, settings.to_owned())];
    files.extend(FILES.map(|name| (name, from(name))));
    for (name, path) in files {
        let to = dir.join(name);
        let copy = || match read(&path)? {
            // Whoever deletes it goes back to what `nvr.toml` says.
            None if name != SETTINGS && to.exists() => fs::remove_file(&to),
            None => Ok(()),
            Some(content) if read(&to)?.as_ref() == Some(&content) => Ok(()),
            Some(content) => write(&to, &content),
        };
        copy().map_err(said(name))?;
    }
    write_new(&dir.join(OWNER), &id).map_err(said(OWNER))?;
    let last = completed(dir);
    // The time is that of the disk, which can be in another computer with another clock.
    if !all || last.is_some_and(|last| (now - last).abs() < DAY_MS) {
        return Ok(());
    }
    for name in DATABASES {
        let (from, to) = (from(name), dir.join(name));
        let Ok(size) = fs::metadata(&from).map(|m| m.len()) else {
            continue;
        };
        let free = machine::Volume::of(dir).map(|v| v.free);
        if free.is_some_and(|free| free / 2 < size) {
            return Err(format!("{name}: there is too little space"));
        }
        keep_fuller(&to, size);
        index::copy(&from, &to, SPEED).map_err(said(name))?;
    }
    write(&dir.join(COMPLETE), b"").map_err(said(COMPLETE))?;
    if last.is_none() {
        info!("settings, names and events are copied to the recording disk from now on");
    }
    Ok(())
}

/// A database that is suddenly much smaller was perhaps begun anew because it was
/// damaged. Then the last copy from before is worth more than the new one.
fn keep_fuller(copy: &Path, new_size: u64) {
    let old_size = fs::metadata(copy).map_or(0, |m| m.len());
    if old_size / 2 > new_size {
        let before = copy.with_extension("before.db");
        let _ = fs::remove_file(&before);
        // Not every disk can do this, and then there is only the new one.
        let _ = fs::hard_link(copy, before);
    }
}

fn write_new(path: &Path, content: &str) -> io::Result<()> {
    if read(path)?.as_deref() == Some(content.as_bytes()) {
        return Ok(());
    }
    write(path, content.as_bytes())
}

/// Prepares the directory. A copy of another installation is put aside and never
/// overwritten: perhaps somebody has only forgotten to use it.
fn belongs(storage: &Storage, dir: &Path, now: i64) -> io::Result<String> {
    let ours = storage.data.join(OWNER);
    let id = match read(&ours)? {
        Some(id) => String::from_utf8_lossy(&id).into_owned(),
        None => {
            let id = crate::login::random().map_err(io::Error::other)?;
            write(&ours, id.as_bytes())?;
            id
        }
    };
    if dir.join(SETTINGS).exists() && read(&dir.join(OWNER))?.as_deref() != Some(id.as_bytes()) {
        let aside = storage.recordings.join(format!("{DIR}-{now}"));
        warn!(
            "there is a copy of the settings of another installation, now in {}",
            aside.display()
        );
        fs::rename(dir, aside)?;
    }
    if !dir.exists() {
        fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    // Before anything else is in it, or it would look like that of somebody else.
    write_new(&dir.join(OWNER), &id)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct Fixture {
        dir: tempfile::TempDir,
        storage: Storage,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            for name in ["data", "rec"] {
                fs::create_dir(dir.path().join(name)).unwrap();
            }
            let root = dir.path().display();
            let text = format!(
                "[storage]\nrecordings='{root}/rec'\ndata='{root}/data'\n\
                 [[camera]]\nname='gate'\nmain='rtsp://h/1'"
            );
            fs::write(dir.path().join("nvr.toml"), &text).unwrap();
            let storage = config::Config::parse(&text, |_| None).unwrap().storage;
            events::People::open(&storage.known_db()).unwrap();
            Self { dir, storage }
        }
        fn keep(&self, now: i64) -> Result<(), String> {
            keep(&self.storage, &self.dir.path().join("nvr.toml"), now, true)
        }
        fn data(&self, name: &str) -> PathBuf {
            self.storage.data.join(name)
        }
        fn copy(&self, name: &str) -> PathBuf {
            self.storage.recordings.join(DIR).join(name)
        }
        fn names(&self, dir: &str) -> Vec<String> {
            let entries = fs::read_dir(self.storage.recordings.join(dir)).unwrap();
            let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<_> = names.collect();
            names.sort();
            names
        }
    }

    #[test]
    fn settings_are_copied_soon_and_databases_once_a_day() {
        let f = Fixture::new();
        let now = now_ms();
        fs::write(f.data("cameras.toml"), "one").unwrap();
        fs::write(f.data("settings.toml"), "days").unwrap();
        fs::write(f.data("sessions.json"), "who is logged in").unwrap();
        f.keep(now).unwrap();
        let all = [
            OWNER,
            "cameras.toml",
            COMPLETE,
            "known.db",
            SETTINGS,
            "settings.toml",
        ];
        assert_eq!(f.names(DIR), all);
        for name in all {
            let mode = f.copy(name).metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{name}");
        }
        let mode = f.copy("").metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);

        fs::write(f.data("cameras.toml"), "two").unwrap();
        fs::remove_file(f.data("settings.toml")).unwrap();
        fs::remove_file(f.copy("known.db")).unwrap();
        f.keep(now + 60_000).unwrap();
        assert_eq!(fs::read(f.copy("cameras.toml")).unwrap(), b"two");
        assert!(!f.copy("settings.toml").exists());
        assert!(!f.copy("known.db").exists(), "only once a day");
        f.keep(now + DAY_MS + 60_000).unwrap();
        assert!(events::People::open_read_only(&f.copy("known.db")).is_ok());
    }

    #[test]
    fn a_new_installation_does_not_overwrite_the_copy_of_an_older_one() {
        let f = Fixture::new();
        fs::write(f.data("cameras.toml"), "sixteen cameras").unwrap();
        f.keep(now_ms()).unwrap();
        // The disk of the system was replaced.
        for name in [OWNER, "cameras.toml"] {
            fs::remove_file(f.data(name)).unwrap();
        }
        f.keep(77).unwrap();
        assert!(!f.copy("cameras.toml").exists());
        let kept = f.storage.recordings.join(".backup-77/cameras.toml");
        assert_eq!(fs::read(kept).unwrap(), b"sixteen cameras");
        // From now on it is ours.
        f.keep(78).unwrap();
        assert_eq!(f.names(""), [DIR, ".backup-77"]);
        // As after install.sh has brought everything back.
        fs::copy(
            f.storage.recordings.join(".backup-77").join(OWNER),
            f.data(OWNER),
        )
        .unwrap();
        fs::remove_dir_all(f.copy("")).unwrap();
        fs::rename(f.storage.recordings.join(".backup-77"), f.copy("")).unwrap();
        f.keep(79).unwrap();
        assert_eq!(f.names(""), [DIR]);
    }

    #[test]
    fn nothing_is_written_where_the_disk_is_missing() {
        let f = Fixture::new();
        let [known, mark] = f.storage.disk_marks();
        fs::write(known, "17\n").unwrap();
        assert!(f.keep(1).unwrap_err().contains("not there"));
        assert!(f.names("").is_empty());
        fs::write(mark, "17\n").unwrap();
        f.keep(1).unwrap();
        // One that is broken does not replace what was good.
        let good = fs::read(f.copy("known.db")).unwrap();
        fs::write(f.data("known.db"), vec![7; 9000]).unwrap();
        for end in ["-wal", "-shm"] {
            let _ = fs::remove_file(f.data(&format!("known.db{end}")));
        }
        assert!(
            f.keep(now_ms() + 2 * DAY_MS)
                .unwrap_err()
                .contains("known.db")
        );
        assert_eq!(fs::read(f.copy("known.db")).unwrap(), good);
    }

    #[test]
    fn a_database_that_was_begun_anew_does_not_replace_all_names() {
        let f = Fixture::new();
        let now = now_ms();
        f.keep(now).unwrap();
        // The last one before had much more in it.
        let full = vec![7; 1_000_000];
        fs::write(f.copy("known.db"), &full).unwrap();
        for day in 1..4 {
            f.keep(now + day * (DAY_MS + 60_000)).unwrap();
        }
        assert!(fs::metadata(f.copy("known.db")).unwrap().len() < 500_000);
        assert_eq!(fs::read(f.copy("known.before.db")).unwrap(), full);
    }

    #[test]
    fn two_installations_do_not_fight_for_the_copy() {
        let f = Fixture::new();
        let (mut one, mut other) = (None, None);
        hold(&mut one, &f.storage).unwrap();
        hold(&mut one, &f.storage).unwrap();
        let problem = hold(&mut other, &f.storage).unwrap_err();
        assert!(problem.contains("another installation"));
        drop(one);
        hold(&mut other, &f.storage).unwrap();
    }

    #[test]
    fn a_file_server_with_another_clock_does_not_get_everything_each_minute() {
        let f = Fixture::new();
        // Its clock is an hour ahead.
        let now = now_ms() - 3_600_000;
        f.keep(now).unwrap();
        fs::remove_file(f.copy("known.db")).unwrap();
        f.keep(now + 60_000).unwrap();
        assert!(!f.copy("known.db").exists());
    }
}
