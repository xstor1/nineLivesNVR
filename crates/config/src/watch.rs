//! Loads the configuration and notices when it is changed while a process runs.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use toml::{Table, Value};

use crate::cameras::{write_private, wrong};
use crate::general::Files;
use crate::{Config, Problems};

/// Files may be unreadable for a while, and whoever broke them repairs them.
const RETRY: Duration = Duration::from_secs(10);
/// The last configuration that worked, passwords included.
const LAST: &str = "last-good.toml";

/// Changes whenever the file is replaced.
type Stamp = Option<(u64, i64, i64, u64)>;

fn stamp(file: &Path) -> Stamp {
    let meta = fs::metadata(file).ok()?;
    Some((meta.ino(), meta.mtime(), meta.mtime_nsec(), meta.len()))
}

/// Which directory it is, whatever is in it.
fn place(files: &[PathBuf; 2]) -> Option<(u64, u64)> {
    let meta = fs::metadata(files[0].parent()?).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// Notices when cameras or settings are changed while a process runs.
pub struct Watch {
    config: PathBuf,
    files: [PathBuf; 2],
    seen: [Stamp; 2],
    /// The directory they are in.
    place: Option<(u64, u64)>,
    /// Why what runs is not what the files say, and since when.
    problem: Option<(String, Instant)>,
    /// Whether what works is written down.
    remembers: bool,
}

impl Watch {
    /// Loads the configuration, too, so that no change can slip in between.
    pub fn start(path: &Path) -> Result<(Config, Self), Problems> {
        let watch = Self::of(path, Files::read(path)?);
        Ok((Config::load(path)?, watch))
    }

    fn of(path: &Path, found: Files) -> Self {
        let files = [found.cameras_path, found.settings_path];
        Self {
            config: path.to_owned(),
            seen: files.each_ref().map(|f| stamp(f)),
            place: place(&files),
            files,
            problem: None,
            remembers: false,
        }
    }

    /// For what must not stop because of a slip in a file: takes the last
    /// configuration that worked if this one does not, and says what is wrong.
    pub fn start_anyway(path: &Path) -> Result<(Config, Self, Option<Problems>), Problems> {
        let (config, mut watch, problems) = match Self::start(path) {
            Ok((config, watch)) => (config, watch, None),
            Err(problems) => {
                let Some((config, files)) = last_good(path) else {
                    return Err(problems);
                };
                let mut watch = Self::of(path, files);
                watch.problem = Some((problems.to_string(), Instant::now()));
                (config, watch, Some(problems))
            }
        };
        watch.remembers = true;
        watch.remember();
        Ok((config, watch, problems))
    }

    /// The new configuration, if something changed since the last call. The same
    /// problem is reported only once.
    pub fn changed(&mut self) -> Option<Result<Config, Problems>> {
        let now = self.files.each_ref().map(|f| stamp(f));
        let again = self.problem.as_ref().is_some_and(|p| p.1.elapsed() > RETRY);
        if now == self.seen && !again {
            return None;
        }
        // Somebody may delete a file to go back to the cameras of `nvr.toml`. But
        // if all of the directory is another one, its disk is gone.
        let result = if place(&self.files) == self.place {
            self.seen = now;
            Config::load(&self.config)
        } else {
            Err(wrong(format!(
                "the directory of {} is gone; restart if that is meant",
                self.files[0].display()
            )))
        };
        match &result {
            Ok(_) => {
                self.problem = None;
                self.remember();
            }
            Err(e) => {
                let text = e.to_string();
                let known = self.problem.as_ref().is_some_and(|p| p.0 == text);
                self.problem = Some((text, Instant::now()));
                if known {
                    return None;
                }
            }
        }
        Some(result)
    }

    /// Without it the next start only depends on the files, so errors are no
    /// reason to stop.
    fn remember(&self) {
        if !self.remembers || self.problem.is_some() {
            return;
        }
        let Ok(files) = Files::read(&self.config) else {
            return;
        };
        let Ok(config) = files.parse() else { return };
        let texts = [
            ("main", Some(&files.main)),
            ("cameras", files.cameras.as_ref()),
            ("settings", files.settings.as_ref()),
        ];
        let texts = texts
            .into_iter()
            .filter_map(|(name, text)| Some((name.to_owned(), Value::from(text?.as_str()))));
        let path = config.storage.data.join(LAST);
        if let Ok(text) = toml::to_string(&Table::from_iter(texts))
            && fs::read_to_string(&path).ok().as_ref() != Some(&text)
        {
            let _ = write_private(&path, &text);
        }
    }
}

/// Finds and loads what [`Watch::remember`] wrote.
fn last_good(path: &Path) -> Option<(Config, Files)> {
    let broken = fs::read_to_string(path).ok()?;
    // The file cannot be parsed, but it still has a line that says where.
    let place = |line: &str| {
        let value = line.trim().strip_prefix("data")?.trim_start();
        let value = value.strip_prefix('=')?.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        Some(PathBuf::from(value[1..].split(quote).next()?))
    };
    let data = broken
        .lines()
        .filter_map(place)
        .find(|d| d.join(LAST).is_file())?;
    let texts: Table = toml::from_str(&fs::read_to_string(data.join(LAST)).ok()?).ok()?;
    let text = |name: &str| Some(texts.get(name)?.as_str()?.to_owned());
    let mut files = Files {
        main: text("main")?,
        cameras: text("cameras"),
        settings: text("settings"),
        cameras_path: PathBuf::new(),
        settings_path: PathBuf::new(),
    };
    let config = files.parse().ok()?;
    files.cameras_path = config.storage.cameras_file();
    files.settings_path = config.storage.settings_file();
    Some((config, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const CAMERAS: &str = "[[camera]]\nname='a'\nmain='rtsp://me:hunter2@10.0.0.1/'\n";

    fn start(cameras: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display();
        let text = format!("[storage]\nrecordings='{root}/rec'\ndata = \"{root}\"\n{cameras}");
        let path = dir.path().join("nvr.toml");
        fs::write(&path, text).unwrap();
        (dir, path)
    }
    /// As if some time had passed.
    fn wait(watch: &mut Watch) {
        let problem = watch.problem.as_mut().unwrap();
        problem.1 = problem.1.checked_sub(2 * RETRY).unwrap();
    }

    #[test]
    fn a_slip_in_a_file_does_not_stop_the_start() {
        let (dir, path) = start(CAMERAS);
        let (_, _, problems) = Watch::start_anyway(&path).unwrap();
        assert!(problems.is_none());
        let last = dir.path().join(LAST);
        let mode = fs::metadata(&last).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        let good = fs::read_to_string(&path).unwrap();
        for bad in [format!("{good}keep_dayz = 3\n"), format!("{good}]] =")] {
            fs::write(&path, bad).unwrap();
            assert!(Watch::start(&path).is_err());
            let (config, mut watch, problems) = Watch::start_anyway(&path).unwrap();
            assert_eq!(config.cameras.len(), 1);
            let told = problems.unwrap().to_string();
            assert!(told.contains("line") && !told.contains("hunter2"), "{told}");
            assert!(watch.changed().is_none());
            // The same is not told again, and what works is not forgotten.
            wait(&mut watch);
            assert!(watch.changed().is_none());
            assert!(fs::read_to_string(&last).unwrap().contains("hunter2"));
            fs::write(&path, &good).unwrap();
            wait(&mut watch);
            assert_eq!(watch.changed().unwrap().unwrap().cameras.len(), 1);
        }
    }

    #[test]
    fn unreadable_cameras_are_not_the_same_as_none() {
        let (dir, path) = start("");
        let file = dir.path().join("cameras.toml");
        fs::write(&file, CAMERAS).unwrap();
        let (config, mut watch) = Watch::start(&path).unwrap();
        assert_eq!(config.cameras.len(), 1);
        // Something is there, but it cannot be read.
        fs::rename(&file, dir.path().join("away")).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(watch.changed().unwrap().is_err());
        assert!(watch.changed().is_none(), "told once");
        assert!(Watch::start(&path).is_err());
        fs::remove_dir(&file).unwrap();
        fs::rename(dir.path().join("away"), &file).unwrap();
        assert_eq!(watch.changed().unwrap().unwrap().cameras.len(), 1);
    }

    #[test]
    fn a_lost_disk_does_not_switch_cameras_off() {
        let (dir, path) = start("");
        let (data, away) = (dir.path().join("data"), dir.path().join("away"));
        let text = fs::read_to_string(&path).unwrap();
        let root = dir.path().display().to_string();
        let own = text.replace(&format!("\"{root}\""), &format!("\"{}\"", data.display()));
        fs::write(&path, own).unwrap();
        fs::create_dir(&data).unwrap();
        fs::write(data.join("cameras.toml"), CAMERAS).unwrap();
        let (_, mut watch) = Watch::start(&path).unwrap();
        fs::rename(&data, &away).unwrap();
        fs::create_dir(&data).unwrap();
        assert!(watch.changed().unwrap().is_err());
        assert!(watch.changed().is_none(), "told once");
        fs::remove_dir(&data).unwrap();
        fs::rename(&away, &data).unwrap();
        wait(&mut watch);
        assert_eq!(watch.changed().unwrap().unwrap().cameras.len(), 1);
    }
}
