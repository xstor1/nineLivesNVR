//! Tells the disk for recordings from the empty directory it is mounted on.
//!
//! If the disk is missing when the computer starts, recordings would fill the
//! system disk, and later nobody would find them.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use tracing::warn;

/// Among the data: the mark of the disk that was used last.
const KNOWN: &str = "recordings-disk";
/// The same on the disk itself.
const MARK: &str = ".recordings-disk";

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text.trim().to_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn new_id() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_nanos().to_string()
}

/// Fails if recordings used to be on a disk of their own and are not now. If nobody
/// can tell, recording is worth more.
pub fn check(root: &Path, data: &Path) -> Result<()> {
    let device = |path: &Path| fs::metadata(path).map(|m| m.dev());
    let recordings = device(root).with_context(|| format!("cannot use {}", root.display()))?;
    match device(data) {
        Ok(other) => check_marks(root, data, recordings != other),
        Err(e) => {
            warn!(
                "nobody knows if this is the right disk, {}: {e}",
                data.display()
            );
            Ok(())
        }
    }
}

fn check_marks(root: &Path, data: &Path, own_disk: bool) -> Result<()> {
    let known = data.join(KNOWN);
    let mark = root.join(MARK);
    let (expected, found) = match (read(&known), read(&mark)) {
        (Ok(expected), Ok(found)) => (expected, found),
        (Err(e), _) | (_, Err(e)) => {
            warn!("nobody knows if this is the right disk, a mark cannot be read: {e}");
            return Ok(());
        }
    };
    if !own_disk {
        ensure!(
            expected.is_none() || expected == found,
            "the recording disk is not mounted, {} is a directory of the system disk; \
             if recordings are to be there from now on, delete {}",
            root.display(),
            known.display()
        );
        return Ok(());
    }
    // Another disk than before is somebody's decision.
    let id = found.clone().unwrap_or_else(new_id);
    for (path, there) in [(&mark, &found), (&known, &expected)] {
        if there.as_ref() != Some(&id)
            && let Err(e) = fs::write(path, format!("{id}\n"))
        {
            warn!("cannot mark the recording disk, {}: {e}", path.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_disk_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| {
            let path = dir.path().join(name);
            fs::create_dir(&path).unwrap();
            path
        };
        let (data, disk, below, other) = (path("data"), path("disk"), path("below"), path("other"));
        // Always on one disk, that is fine.
        check(&below, &data).unwrap();
        assert!(!data.join(KNOWN).exists());

        check_marks(&disk, &data, true).unwrap();
        check_marks(&disk, &data, true).unwrap();
        let error = check_marks(&below, &data, false).unwrap_err().to_string();
        assert!(error.contains("not mounted"), "{error}");
        // A new disk, and recordings that were moved together with their mark.
        check_marks(&other, &data, true).unwrap();
        check_marks(&other, &data, false).unwrap();
        assert!(check_marks(&disk, &data, false).is_err());
        fs::remove_file(data.join(KNOWN)).unwrap();
        check_marks(&below, &data, false).unwrap();
        // Something that cannot be read says nothing about the disk.
        fs::create_dir(data.join(KNOWN)).unwrap();
        check_marks(&below, &data, false).unwrap();
        check(&disk, &dir.path().join("nothing")).unwrap();
    }
}
