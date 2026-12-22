//! Finds recorded segments and reads their frames.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::Codec;
use crate::frames;
use crate::gaps::RecordedFrame;

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub path: PathBuf,
    pub start: f64,
}

/// Sorted content of a directory. A missing one is empty: a recorder that wrote
/// nothing has to show up as a gap in the report, not end the evaluation.
fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut list = fs::read_dir(dir)
        .with_context(|| format!("cannot read {}", dir.display()))?
        .map(|e| Ok(e?.path()))
        .collect::<Result<Vec<_>>>()?;
    list.sort();
    Ok(list)
}

fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
}

/// Segments of the reference recorder in the order they were written.
///
/// Files are called `RUN-EPOCH.mp4`. The clock may be moved during a test, so the
/// order comes from the list FFmpeg keeps per run; files missing there (the run
/// was interrupted) follow at its end.
pub fn reference(dir: &Path) -> Result<Vec<Segment>> {
    let mut runs: BTreeMap<String, Vec<(u64, PathBuf)>> = BTreeMap::new();
    for path in entries(dir)? {
        let parsed = name(&path)
            .strip_suffix(".mp4")
            .and_then(|n| n.split_once('-'))
            .and_then(|(run, epoch)| Some((run.to_owned(), epoch.parse().ok()?)));
        if let Some((run, epoch)) = parsed {
            runs.entry(run).or_default().push((epoch, path));
        }
    }
    let mut segments = Vec::new();
    for (run, files) in runs {
        let list = fs::read_to_string(dir.join(format!("{run}.csv"))).unwrap_or_default();
        let listed: Vec<_> = list.lines().filter_map(|l| l.split(',').next()).collect();
        let position = |p: &Path| {
            listed
                .iter()
                .position(|l| name(Path::new(l)) == name(p))
                .unwrap_or(usize::MAX)
        };
        let mut files = files;
        files.sort_by_key(|(epoch, path)| (position(path), *epoch));
        segments.extend(files.into_iter().map(|(e, path)| Segment {
            path,
            start: e as f64,
        }));
    }
    Ok(segments)
}

/// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
fn days_since_epoch(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Start of `YYYY-MM-DD/HH/camera/MM.SS.mp4`, in UTC.
fn frigate_start(date: &str, hour: &str, file: &str) -> Option<f64> {
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let days = days_since_epoch(d.next()??, d.next()??, d.next()??);
    let (minute, second) = file.strip_suffix(".mp4")?.split_once('.')?;
    let clock = hour.parse::<i64>().ok()? * 3600
        + minute.parse::<i64>().ok()? * 60
        + second.parse::<i64>().ok()?;
    Some((days * 86_400 + clock) as f64)
}

pub fn frigate(dir: &Path, camera: &str) -> Result<Vec<Segment>> {
    let mut segments = Vec::new();
    for date in entries(&dir.join("recordings"))? {
        for hour in entries(&date)? {
            let camera_dir = hour.join(camera);
            if !camera_dir.is_dir() {
                continue;
            }
            for path in entries(&camera_dir)? {
                if let Some(start) = frigate_start(name(&date), name(&hour), name(&path)) {
                    segments.push(Segment { path, start });
                }
            }
        }
    }
    segments.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(segments)
}

/// Frames of all segments, and how many segments could not be read.
pub fn read(segments: &[Segment], codec: Codec) -> (Vec<RecordedFrame>, u64) {
    let mut frames = Vec::new();
    let mut unreadable = 0;
    for segment in segments {
        match frames::packets(&segment.path, codec) {
            Ok(packets) if !packets.is_empty() => {
                let first = packets[0].pts_s;
                frames.extend(packets.iter().map(|p| RecordedFrame {
                    time: segment.start + p.pts_s - first,
                    hash: p.hash,
                }));
            }
            _ => unreadable += 1,
        }
    }
    (frames, unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_without_any_recording_is_reported_as_a_gap() {
        let missing = Path::new("/nonexistent/cam08");
        assert_eq!(reference(missing).unwrap(), vec![]);
        assert_eq!(frigate(missing, "cam08").unwrap(), vec![]);
        let result = crate::gaps::analyze(&[], &[], (0.0, 100.0), 0.0, &[]);
        assert_eq!(result.unplanned().count(), 1);
    }

    #[test]
    fn converts_frigate_paths_to_time() {
        assert_eq!(
            frigate_start("1970-01-02", "01", "02.03.mp4"),
            Some(90_123.0)
        );
        assert_eq!(
            frigate_start("2024-02-29", "00", "00.00.mp4"),
            Some(1_709_164_800.0)
        );
        assert_eq!(frigate_start("2024-02-29", "00", "x.mp4"), None);
    }

    #[test]
    fn reference_segments_keep_writing_order_when_the_clock_moves() {
        let dir = std::env::temp_dir().join(format!("testkit-order-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for f in [
            "00001-100.mp4",
            "00001-3710.mp4",
            "00001-120.mp4",
            "00001-130.mp4",
            "x.log",
        ] {
            fs::write(dir.join(f), "").unwrap();
        }
        fs::write(dir.join("00002-90.mp4"), "").unwrap();
        fs::write(
            dir.join("00001.csv"),
            "00001-100.mp4,0,1\n00001-3710.mp4,1,2\n00001-120.mp4,2,3\n",
        )
        .unwrap();
        let starts: Vec<_> = reference(&dir).unwrap().iter().map(|s| s.start).collect();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(starts, [100.0, 3710.0, 120.0, 130.0, 90.0]);
    }
}
