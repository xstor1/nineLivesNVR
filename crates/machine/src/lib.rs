//! How busy the computer and its processes are, read from what Linux tells
//! everybody. In a container `/proc` shows the whole computer, except for other
//! processes; so each process reports its own share.

mod faults;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub use faults::{Fault, Faults};
use serde::{Deserialize, Serialize};

/// Linux reports processor time in these units to programs, on every machine.
const TICKS_PER_S: u64 = 100;
/// Unit of `/proc/diskstats`, whatever the disk uses.
const SECTOR: u64 = 512;

/// What one process takes. Kept in the status that it stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Process {
    /// Processor time since the start, of all threads together.
    pub cpu_ms: u64,
    /// Its own, without programs and libraries that are only mapped from disk.
    pub memory_bytes: u64,
}

impl Process {
    /// Of the caller. Zero if it cannot be read.
    pub fn own() -> Self {
        let read = |file| fs::read_to_string(file).unwrap_or_default();
        Self {
            cpu_ms: own_cpu(&read("/proc/self/stat")).unwrap_or(0),
            memory_bytes: kilobytes(&read("/proc/self/status"), "RssAnon:").unwrap_or(0),
        }
    }
}

fn own_cpu(stat: &str) -> Option<u64> {
    // The name of the program may contain anything, even brackets and spaces.
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some((user + system) * 1000 / TICKS_PER_S)
}

/// A line such as `MemTotal:  123 kB`.
fn kilobytes(text: &str, name: &str) -> Option<u64> {
    let line = text.lines().find_map(|l| l.strip_prefix(name))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
}

/// Time of all processors together since the computer started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cpu {
    pub busy: u64,
    pub total: u64,
}

impl Cpu {
    pub fn read() -> Option<Self> {
        Self::parse(&fs::read_to_string("/proc/stat").ok()?)
    }
    fn parse(stat: &str) -> Option<Self> {
        let line = stat.lines().find_map(|l| l.strip_prefix("cpu "))?;
        // Guests are counted among user time already.
        let times: Vec<u64> = line
            .split_whitespace()
            .take(8)
            .map_while(|v| v.parse().ok())
            .collect();
        let total = times.iter().sum();
        // Idle, and waiting for a disk, which leaves the processor free.
        let idle = times.get(3)? + times.get(4)?;
        Some(Self {
            busy: total - idle,
            total,
        })
    }
    /// From 0 to 1. `None` if no time has passed.
    pub fn since(&self, before: &Self) -> Option<f64> {
        let total = self.total.checked_sub(before.total).filter(|t| *t > 0)?;
        let busy = self.busy.saturating_sub(before.busy);
        Some((busy as f64 / total as f64).min(1.0))
    }
}

pub fn processors() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    /// Without what the system would give back at once.
    pub used: u64,
}

impl Memory {
    pub fn read() -> Option<Self> {
        Self::parse(&fs::read_to_string("/proc/meminfo").ok()?)
    }
    fn parse(text: &str) -> Option<Self> {
        let total = kilobytes(text, "MemTotal:")?;
        let free = kilobytes(text, "MemAvailable:")?;
        Some(Self {
            total,
            used: total.saturating_sub(free),
        })
    }
}

/// Of the processor, in degrees Celsius. `None` if the board does not tell.
pub fn temperature() -> Option<f64> {
    hottest(Path::new("/sys/class/hwmon"))
}

fn hottest(sensors: &Path) -> Option<f64> {
    let read = |path: &Path| fs::read_to_string(path).ok();
    fs::read_dir(sensors)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|chip| {
            let name = read(&chip.join("name")).unwrap_or_default();
            matches!(
                name.trim(),
                "coretemp" | "k10temp" | "zenpower" | "cpu_thermal"
            )
        })
        // The first one is that of the whole processor.
        .filter_map(|chip| read(&chip.join("temp1_input"))?.trim().parse::<f64>().ok())
        .map(|thousandths| thousandths / 1000.0)
        .reduce(f64::max)
}

/// The file system that a directory is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    /// The same for directories on the same file system.
    pub device: u64,
    pub total: u64,
    pub free: u64,
}

impl Volume {
    pub fn of(directory: &Path) -> Option<Self> {
        let device = fs::metadata(directory).ok()?.dev();
        let v = rustix::fs::statvfs(directory).ok()?;
        Some(Self {
            device,
            total: v.f_blocks * v.f_frsize,
            free: v.f_bavail * v.f_frsize,
        })
    }
}

/// What a disk has done since the computer started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disk {
    pub read_bytes: u64,
    pub written_bytes: u64,
    /// Time in which at least one request was waiting.
    pub busy_ms: u64,
}

impl Disk {
    /// `None` for file systems over a network or over several disks.
    pub fn read(device: u64) -> Option<Self> {
        let number = (rustix::fs::major(device), rustix::fs::minor(device));
        Self::parse(&fs::read_to_string("/proc/diskstats").ok()?, number)
    }
    fn parse(text: &str, (major, minor): (u32, u32)) -> Option<Self> {
        text.lines().find_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
            if (number(0)?, number(1)?) != (major.into(), minor.into()) {
                return None;
            }
            Some(Self {
                read_bytes: number(5)? * SECTOR,
                written_bytes: number(9)? * SECTOR,
                busy_ms: number(12)?,
            })
        })
    }
}

/// The graphics card. What it does not tell is missing.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    /// Shares of time from 0 to 1.
    pub busy: Option<f64>,
    pub decoder: Option<f64>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub temperature: Option<f64>,
    pub watts: Option<f64>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    #[test]
    fn processor_time_is_told_from_waiting() {
        let read = |line: &str| Cpu::parse(&format!("{line}\ncpu0 1 1 1 1 1 1 1 1 0 0\n")).unwrap();
        let before = read("cpu  100 10 40 800 50 0 0 0 7 0");
        assert_eq!((before.busy, before.total), (150, 1000));
        let after = read("cpu  140 10 50 900 100 0 0 0 9 0");
        assert_eq!(after.since(&before), Some(0.25));
        assert_eq!(before.since(&before), None);
        assert_eq!(before.since(&after), None, "the computer started again");
        assert_eq!(Cpu::parse("cpu  1 2"), None);
    }

    #[test]
    fn memory_that_can_be_given_back_is_not_used() {
        let text = "MemTotal:       1000 kB\nMemFree:   10 kB\nMemAvailable:    600 kB\n";
        let memory = Memory::parse(text).unwrap();
        assert_eq!((memory.total, memory.used), (1_024_000, 409_600));
        assert_eq!(Memory::parse("MemTotal: x kB"), None);
    }

    #[test]
    fn disks_are_found_by_number() {
        let text = " 259  0 nvme0n1 9 9 9 9 9 9 9 9 9 9 9\n\
                    \x20  8  1 sda1 676612 447260 1000 12930234 122638070 29903688 3000 2272941842 0 5000 2285872077 0 0\n";
        let disk = Disk::parse(text, (8, 1)).unwrap();
        assert_eq!((disk.read_bytes, disk.written_bytes), (512_000, 1_536_000));
        assert_eq!(disk.busy_ms, 5000);
        assert_eq!(Disk::parse(text, (8, 2)), None);
        assert_eq!(Disk::parse("8 1 sda1 1", (8, 1)), None);
    }

    #[test]
    fn a_process_knows_what_it_takes() {
        let stat = "7 (a) b (c) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0 20 0";
        assert_eq!(own_cpu(stat), Some(3000));
        assert_eq!(own_cpu("nonsense"), None);
        assert!(Process::own().memory_bytes > 100_000);
    }

    #[test]
    fn only_the_processor_counts_among_sensors() {
        let dir = tempfile::tempdir().unwrap();
        for (chip, name, value) in [("a", "nvme", "90000"), ("b", "coretemp", "44500")] {
            let chip = dir.path().join(chip);
            fs::create_dir(&chip).unwrap();
            fs::write(chip.join("name"), format!("{name}\n")).unwrap();
            fs::write(chip.join("temp1_input"), format!("{value}\n")).unwrap();
        }
        assert_eq!(hottest(dir.path()), Some(44.5));
        assert_eq!(hottest(&dir.path().join("none")), None);
    }

    #[test]
    fn directories_tell_their_volume() {
        let dir = tempfile::tempdir().unwrap();
        let volume = Volume::of(dir.path()).unwrap();
        assert!(volume.total >= volume.free && volume.total > 0);
        assert_eq!(Volume::of(&dir.path().join("none")), None);
    }
}
