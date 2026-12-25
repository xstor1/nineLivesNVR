//! Errors of a disk that the kernel tells everybody about, without any rights.
//!
//! What the disk knows about itself (SMART) needs an administrator. But a disk that
//! does not answer, or whose cable is bad, leaves its mark here, often long before
//! anything is lost.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    /// It did not answer in time.
    Timeout,
    /// It could not read or write a place.
    Media,
    /// What arrived was broken, which is often the cable.
    Link,
    /// The file system found something wrong.
    Files,
}

/// The files of the kernel about one disk, and what was in them.
#[derive(Debug)]
pub struct Faults {
    /// A list for each disk behind it, and the time of the newest entry.
    lists: Vec<(PathBuf, Stamp)>,
    /// Of ext4, with the time of the last error.
    files: Option<(PathBuf, u64)>,
}

/// Seconds and parts of them since some moment before the computer started.
type Stamp = (u64, u64);

impl Faults {
    /// What is known already does not count, because nobody can tell its time.
    pub fn of(device: u64) -> Self {
        Self::below(Path::new("/sys"), device)
    }

    fn below(sys: &Path, device: u64) -> Self {
        let (major, minor) = (rustix::fs::major(device), rustix::fs::minor(device));
        let place = fs::canonicalize(sys.join(format!("dev/block/{major}:{minor}")));
        let Ok(place) = place else {
            return Self {
                lists: Vec::new(),
                files: None,
            };
        };
        let mut lists = Vec::new();
        find(sys, &place, &mut lists, 0);
        lists.sort();
        lists.dedup();
        let newest = |list: PathBuf| {
            let stamp = entries(&list).map(|(at, _)| at).max().unwrap_or_default();
            (list, stamp)
        };
        let files = place.file_name().map(|name| {
            let file = sys.join("fs/ext4").join(name).join("last_error_time");
            let last = seconds(&file).unwrap_or(0);
            (file, last)
        });
        Self {
            lists: lists.into_iter().map(newest).collect(),
            files: files.filter(|(file, _)| file.exists()),
        }
    }

    /// What has happened since the last time somebody asked.
    pub fn new_ones(&mut self) -> Vec<Fault> {
        let mut found = Vec::new();
        for (list, newest) in &mut self.lists {
            let before = *newest;
            for (at, text) in entries(list).filter(|(at, _)| *at > before) {
                found.extend(fault(&text));
                *newest = at.max(*newest);
            }
        }
        if let Some((file, last)) = &mut self.files {
            let now = seconds(file).unwrap_or(*last);
            if now > *last {
                *last = now;
                found.push(Fault::Files);
            }
        }
        found
    }
}

/// The lists of the disk that `place` is on, or of all disks that it is made of.
fn find(sys: &Path, place: &Path, lists: &mut Vec<PathBuf>, depth: u32) {
    // An encrypted volume on a volume group on a mirror is three.
    if depth > 8 {
        return;
    }
    let part_of = |p: &Path| p.join("slaves");
    let below = [Some(place), place.parent()];
    for slaves in below.into_iter().flatten().map(part_of) {
        for slave in fs::read_dir(slaves).into_iter().flatten().flatten() {
            if let Ok(slave) = fs::canonicalize(slave.path()) {
                find(sys, &slave, lists, depth + 1);
            }
        }
    }
    let is_port = |p: &&Path| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let number = name.strip_prefix("ata").unwrap_or_default();
        !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    };
    let Some(port) = place.ancestors().find(is_port) else {
        return;
    };
    let devices = fs::read_dir(sys.join("class/ata_device"));
    for device in devices.into_iter().flatten().flatten() {
        if let Ok(path) = fs::canonicalize(device.path())
            && path.starts_with(port)
        {
            lists.push(path.join("ering"));
        }
    }
}

/// Lines such as `[20813568.056000000]Timeout`.
fn entries(list: &Path) -> impl Iterator<Item = (Stamp, String)> + use<> {
    let text = fs::read_to_string(list).unwrap_or_default();
    let lines: Vec<_> = text.lines().filter_map(entry).collect();
    lines.into_iter()
}

fn entry(line: &str) -> Option<(Stamp, String)> {
    let (at, text) = line.trim().strip_prefix('[')?.split_once(']')?;
    let (seconds, parts) = at.trim().split_once('.')?;
    let at = (seconds.parse().ok()?, parts.parse().ok()?);
    Some((at, text.trim().to_owned()))
}

/// One error can have several names, such as `DeviceError, MediaError`. Others are
/// no sign of a bad disk, such as a command that it does not know.
fn fault(text: &str) -> Option<Fault> {
    let has = |name: &str| text.split(',').any(|part| part.trim() == name);
    let names = [
        ("MediaError", Fault::Media),
        ("BusError", Fault::Link),
        ("Timeout", Fault::Timeout),
    ];
    let known = names.into_iter().find(|(name, _)| has(name));
    known.map(|(_, fault)| fault)
}

fn seconds(file: &Path) -> Option<u64> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// As on a real computer: a partition of the disk at the third port, and
    /// another disk at the fourth.
    struct Sys(tempfile::TempDir);

    impl Sys {
        fn new() -> Self {
            let this = Self(tempfile::tempdir().unwrap());
            let port = |n: u32, disk: &str| {
                let part = format!("devices/{n}/ata{n}/host/block/{disk}/{disk}1");
                let device = format!("devices/{n}/ata{n}/link{n}/dev{n}.0/ata_device/dev{n}.0");
                fs::create_dir_all(this.path(&part)).unwrap();
                fs::create_dir_all(this.path(&device)).unwrap();
                this.link(&device, &format!("class/ata_device/dev{n}.0"));
                this.link(&part, &format!("dev/block/8:{n}"));
            };
            port(3, "sda");
            port(4, "sdb");
            this.write("fs/ext4/sda1/last_error_time", "0\n");
            this.tell(3, "[17179569.976000000]Unknown\n");
            this.tell(4, "");
            this
        }
        fn path(&self, path: &str) -> PathBuf {
            self.0.path().join(path)
        }
        fn link(&self, to: &str, from: &str) {
            fs::create_dir_all(self.path(from).parent().unwrap()).unwrap();
            symlink(self.path(to), self.path(from)).unwrap();
        }
        fn write(&self, path: &str, text: &str) {
            fs::create_dir_all(self.path(path).parent().unwrap()).unwrap();
            fs::write(self.path(path), text).unwrap();
        }
        fn tell(&self, port: u32, text: &str) {
            self.write(&format!("class/ata_device/dev{port}.0/ering"), text);
        }
        fn faults(&self, minor: u32) -> Faults {
            Faults::below(self.0.path(), rustix::fs::makedev(8, minor))
        }
    }

    const OLD: &str = "[20813488.184000000]Timeout\n[17179569.976000000]Unknown\n";

    #[test]
    fn only_new_errors_of_this_disk_count() {
        let sys = Sys::new();
        sys.tell(3, OLD);
        let (mut faults, mut other) = (sys.faults(3), sys.faults(4));
        assert_eq!(faults.new_ones(), []);
        let new = "[20813529.144000000]DeviceError, MediaError\n[20813529.000000001]DeviceError\n";
        sys.tell(3, &format!("[20813568.056000000]Timeout\n{new}{OLD}"));
        assert_eq!(faults.new_ones(), [Fault::Timeout, Fault::Media]);
        assert_eq!(faults.new_ones(), [], "told once");
        assert_eq!(other.new_ones(), []);
        // Files that are gone or unreadable say nothing.
        sys.tell(3, "nonsense\n[]\n[x.y]Timeout\n");
        assert_eq!(faults.new_ones(), []);
    }

    #[test]
    fn the_file_system_is_heard_as_well() {
        let sys = Sys::new();
        let mut faults = sys.faults(3);
        sys.write("fs/ext4/sda1/last_error_time", "1798165598\n");
        assert_eq!(faults.new_ones(), [Fault::Files]);
        assert_eq!(faults.new_ones(), []);
        // It stays there for years and was seen before.
        assert_eq!(sys.faults(3).new_ones(), []);
    }

    #[test]
    fn a_volume_of_several_disks_has_the_errors_of_all() {
        let sys = Sys::new();
        fs::create_dir_all(sys.path("devices/virtual/block/dm-0/slaves")).unwrap();
        for (port, part) in [(3, "sda"), (4, "sdb")] {
            let disk = format!("devices/{port}/ata{port}/host/block/{part}/{part}1");
            let slave = format!("devices/virtual/block/dm-0/slaves/{part}1");
            sys.link(&disk, &slave);
        }
        sys.link("devices/virtual/block/dm-0", "dev/block/8:9");
        let mut faults = sys.faults(9);
        sys.tell(4, "[5.000000000]BusError\n");
        assert_eq!(faults.new_ones(), [Fault::Link]);
        assert_eq!(sys.faults(77).new_ones(), [], "there is no such disk");
    }
}
