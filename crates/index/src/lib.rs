//! Database of recorded segments and camera status.
//!
//! Only `record` writes to it. It holds nothing that cannot be rebuilt from the
//! files on disk.

use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use tracing::warn;

pub use rusqlite::Error;
pub type Result<T> = rusqlite::Result<T>;

/// Media time runs at the clock rate of RTP video.
pub const TICKS_PER_S: i64 = 90_000;
/// A segment is closed after this time even without a keyframe.
pub const MAX_SEGMENT_MS: i64 = 300_000;

/// The ending of a copy from before an update, and how long it is kept.
const COPY: &str = "before-update.db";
/// Until it is complete, so that nobody takes a part of a database for all of it.
const PART: &str = "before-update.part";
/// Only one thread at a time upgrades a database. The others then find it done.
static UPGRADING: Mutex<()> = Mutex::new(());
const KEEP_COPY: Duration = Duration::from_secs(7 * 24 * 3600);

/// Each entry upgrades the database by one version. Never change an old one.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE segment (
        camera         TEXT    NOT NULL,
        start_ms       INTEGER NOT NULL,
        duration_ms    INTEGER NOT NULL,
        media_start    INTEGER NOT NULL,
        media_duration INTEGER NOT NULL,
        bytes          INTEGER NOT NULL,
        init_len       INTEGER NOT NULL,
        key            INTEGER NOT NULL,
        done           INTEGER NOT NULL,
        lost_packets   INTEGER NOT NULL,
        codec          TEXT    NOT NULL,
        width          INTEGER NOT NULL,
        height         INTEGER NOT NULL,
        PRIMARY KEY (camera, start_ms)
    ) WITHOUT ROWID;
    CREATE INDEX segment_by_time ON segment (start_ms, bytes);
    CREATE INDEX segment_open ON segment (camera) WHERE done = 0;
    CREATE TABLE status (
        name TEXT PRIMARY KEY,
        json TEXT NOT NULL
    ) WITHOUT ROWID;
",
    "
    ALTER TABLE segment ADD COLUMN damaged_from_ms INTEGER;
    ALTER TABLE segment ADD COLUMN damaged_to_ms INTEGER;
",
];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Segment {
    pub camera: String,
    /// Wall clock, milliseconds since 1970. Together with `camera` it is the
    /// identity of the segment and determines the file name.
    pub start_ms: i64,
    pub duration_ms: i64,
    /// Media time of the first frame, in ticks. Continues over segments of one
    /// connection.
    pub media_start: i64,
    pub media_duration: i64,
    /// Length of the usable part of the file.
    pub bytes: i64,
    /// Length of the file header, needed by players before any video.
    pub init_len: i64,
    /// Starts with a keyframe, so playback can begin here.
    pub key: bool,
    /// Will not grow any more.
    pub done: bool,
    pub lost_packets: i64,
    /// Where the picture stands still or falls apart because of that: from the last
    /// picture before to the next keyframe, in milliseconds since the start. One
    /// period for all of the file, empty if only a gap before it came of it. Older
    /// versions did not store it.
    pub damage: Option<(i64, i64)>,
    pub codec: String,
    pub width: i64,
    pub height: i64,
}

impl Segment {
    pub fn end_ms(&self) -> i64 {
        self.start_ms + self.duration_ms
    }

    pub fn path(&self, root: &Path) -> PathBuf {
        path(root, &self.camera, self.start_ms)
    }

    /// The time of the damage. All of the file if nothing more is known.
    pub fn damaged(&self) -> Option<(i64, i64)> {
        match self.damage {
            Some((from, to)) => (from < to).then(|| (self.start_ms + from, self.start_ms + to)),
            None => (self.lost_packets > 0).then(|| (self.start_ms, self.end_ms())),
        }
    }

    /// Whether playback runs from this segment into `next` without a break.
    pub fn continues_in(&self, next: &Segment) -> bool {
        next.media_start == self.media_start + self.media_duration
            && next.media_start != 0
            && (&next.codec, next.width, next.height) == (&self.codec, self.width, self.height)
    }
}

/// `CAMERA/YYYY-MM-DD/HH/START_MS.mp4`, in UTC.
pub fn path(root: &Path, camera: &str, start_ms: i64) -> PathBuf {
    let hour = jiff::Timestamp::from_millisecond(start_ms)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .strftime("%Y-%m-%d/%H")
        .to_string();
    root.join(camera).join(hour).join(format!("{start_ms}.mp4"))
}

/// Start time from a file name made by [`path`].
pub fn start_from_path(path: &Path) -> Option<i64> {
    path.file_name()?
        .to_str()?
        .strip_suffix(".mp4")?
        .parse()
        .ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Connecting,
    Recording,
    /// Not connected, waiting before the next attempt.
    Waiting,
}

/// Counters start at zero when `record` starts.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraStatus {
    pub state: State,
    pub since_ms: i64,
    /// Why the camera does not work. Never contains its address or password.
    pub error: Option<String>,
    /// Packets get lost, so that whole pictures are missing in the recording.
    pub damaged: bool,
    pub last_frame_ms: Option<i64>,
    pub codec: String,
    pub width: i64,
    pub height: i64,
    pub frames: u64,
    pub bytes: u64,
    pub lost_packets: u64,
    pub connections: u64,
    /// Received but not yet written.
    pub queued_bytes: u64,
    /// The largest share of its buffer that waited for the disk, and when. With all
    /// of it the camera is not read any more, and loses video a little later.
    pub fullest: f64,
    pub fullest_ms: i64,
    pub write_errors: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderStatus {
    pub started_ms: i64,
    pub heartbeat_ms: i64,
    pub free_bytes: u64,
    /// Problem that concerns all cameras, such as a full disk.
    pub error: Option<String>,
    pub process: machine::Process,
}

/// Row name of [`RecorderStatus`]; cannot be the name of a camera.
const RECORDER: &str = "*";

/// What the recordings of one camera take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub camera: String,
    pub bytes: i64,
    /// Only what was recorded since the time that was asked for.
    pub recent_bytes: i64,
    /// How long that is. Cameras may be off.
    pub recent_ms: i64,
    pub oldest_ms: i64,
}

pub struct Index {
    conn: Connection,
}

fn segment(row: &Row<'_>) -> Result<Segment> {
    Ok(Segment {
        camera: row.get(0)?,
        start_ms: row.get(1)?,
        duration_ms: row.get(2)?,
        media_start: row.get(3)?,
        media_duration: row.get(4)?,
        bytes: row.get(5)?,
        init_len: row.get(6)?,
        key: row.get(7)?,
        done: row.get(8)?,
        lost_packets: row.get(9)?,
        codec: row.get(10)?,
        width: row.get(11)?,
        height: row.get(12)?,
        damage: row.get::<_, Option<i64>>(13)?.zip(row.get(14)?),
    })
}

const COLUMNS: &str = "camera, start_ms, duration_ms, media_start, media_duration, bytes, \
    init_len, key, done, lost_packets, codec, width, height, damaged_from_ms, damaged_to_ms";

/// Opens a database of this program for its only writer and upgrades it. Each
/// migration raises the version by one.
pub fn open(path: &Path, migrations: &[&str]) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // A power failure may take the last seconds, but does not damage the file.
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    sort_in_memory(&conn)?;
    let _alone = UPGRADING.lock().unwrap_or_else(PoisonError::into_inner);
    let version = version(&conn)?;
    if version as usize > migrations.len() {
        return Err(Error::InvalidParameterName(format!(
            "database version {version} was made by a newer program"
        )));
    }
    let copy = path.with_extension(COPY);
    if version > 0 && (version as usize) < migrations.len() {
        // Going on without a copy is better than not going on.
        if let Err(e) = keep_a_copy(&conn, path, &copy) {
            warn!("no copy of {} from before the update: {e}", path.display());
        }
    } else if is_older(&copy, KEEP_COPY) {
        // Whatever was deleted since then is still in it.
        let _ = std::fs::remove_file(&copy);
    }
    // All or none. Otherwise the next start would keep a copy of a half of them.
    let tx = conn.transaction()?;
    for (number, sql) in (1u32..).zip(migrations).skip(version as usize) {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", number)?;
    }
    tx.commit()?;
    Ok(conn)
}

fn version(conn: &Connection) -> Result<u32> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

/// An older program cannot use a database that a newer one has changed, so this is
/// the way back. `install.sh` knows the name.
fn keep_a_copy(conn: &Connection, path: &Path, copy: &Path) -> std::io::Result<()> {
    let part = path.with_extension(PART);
    let _ = std::fs::remove_file(&part);
    let size = std::fs::metadata(path)?.len();
    let volume = path.parent().and_then(machine::Volume::of);
    if volume.is_some_and(|v| !fits(size, v.free)) {
        return Err(std::io::Error::other("there is too little space"));
    }
    let name = part.to_str().ok_or(std::io::ErrorKind::InvalidFilename)?;
    let done = conn
        .execute("VACUUM INTO ?1", [name])
        .map_err(std::io::Error::other)
        .and_then(|_| std::fs::File::open(&part)?.sync_all())
        .and_then(|()| std::fs::rename(&part, copy));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// So many pages are copied at a time.
const PAGES: i32 = 256;

/// Copies a database as it is at this moment, while others use it. Not faster than so
/// many bytes per second, because the recorder may write to the same disk.
pub fn copy(from: &Path, to: &Path, bytes_per_s: u64) -> std::io::Result<()> {
    let part = to.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let done = copy_pages(from, &part, bytes_per_s)
        .and_then(|()| is_whole(&part))
        .and_then(|()| std::fs::File::open(&part)?.sync_all())
        .and_then(|()| std::fs::rename(&part, to));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// The last good copy must not be replaced by one of a database on a dying disk.
fn is_whole(part: &Path) -> std::io::Result<()> {
    let other = std::io::Error::other::<Error>;
    let copy = Connection::open(part).map_err(other)?;
    let found: String = copy
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(other)?;
    if found == "ok" {
        return Ok(());
    }
    Err(std::io::Error::other("it is damaged"))
}

fn copy_pages(from: &Path, part: &Path, bytes_per_s: u64) -> std::io::Result<()> {
    let other = std::io::Error::other::<Error>;
    let file = std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(part)?;
    let source = open_read_only(from).map_err(other)?;
    let page: u32 = source
        .pragma_query_value(None, "page_size", |r| r.get(0))
        .map_err(other)?;
    let takes = Duration::from_secs_f64(f64::from(PAGES) * f64::from(page) / bytes_per_s as f64);
    // Without this, whatever is written meanwhile would make it begin again.
    source.execute_batch("BEGIN").map_err(other)?;
    let count = "SELECT COUNT(*) FROM sqlite_schema";
    source
        .query_row(count, [], |r| r.get::<_, i64>(0))
        .map_err(other)?;
    let mut target = Connection::open(part).map_err(other)?;
    // A part of it is worth nothing, so nobody has to repair one.
    target
        .pragma_update(None, "journal_mode", "OFF")
        .map_err(other)?;
    target
        .pragma_update(None, "synchronous", "OFF")
        .map_err(other)?;
    let backup = Backup::new(&source, &mut target).map_err(other)?;
    let mut busy = 0;
    loop {
        let begun = Instant::now();
        match backup.step(PAGES).map_err(other)? {
            StepResult::Done => return Ok(()),
            StepResult::More => busy = 0,
            _ if busy < 100 => busy += 1,
            _ => return Err(std::io::ErrorKind::ResourceBusy.into()),
        }
        // Little by little, or the recorder would have to wait for all of it.
        file.sync_data()?;
        std::thread::sleep(takes.saturating_sub(begun.elapsed()));
    }
}

/// The database itself needs space as well, and so does everything beside it.
fn fits(size: u64, free: u64) -> bool {
    free / 3 > size
}

fn is_older(file: &Path, age: Duration) -> bool {
    let changed = std::fs::metadata(file).and_then(|m| m.modified());
    changed.is_ok_and(|t| t.elapsed().is_ok_and(|e| e > age))
}

/// Makes room for a new database if this one is damaged. Whoever still has the old one
/// open keeps it.
pub fn put_aside(path: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", path.display()));
        let to = PathBuf::from(format!("{}.damaged{suffix}", path.display()));
        match std::fs::rename(&from, &to) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

pub fn open_read_only(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    sort_in_memory(&conn)?;
    Ok(conn)
}

/// Otherwise larger results are sorted in a temporary file, and in a container
/// that is read-only the question fails as soon as there is enough data.
fn sort_in_memory(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "temp_store", "MEMORY")
}

impl Index {
    /// Opens the database for writing and upgrades it if needed.
    pub fn open(path: &Path) -> Result<Self> {
        open(path, MIGRATIONS).map(|conn| Self { conn })
    }

    pub fn open_read_only(path: &Path) -> Result<Self> {
        open_read_only(path).map(|conn| Self { conn })
    }

    /// Whether opening it for writing takes a while, because it is upgraded.
    pub fn is_of_an_older_version(path: &Path) -> bool {
        let found = open_read_only(path).and_then(|conn| version(&conn));
        found.is_ok_and(|v| v > 0 && (v as usize) < MIGRATIONS.len())
    }

    /// Whether `error` means that the file is damaged, not just unavailable.
    pub fn is_corrupt(error: &Error) -> bool {
        matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
        )
    }

    pub fn save<'a>(&mut self, segments: impl IntoIterator<Item = &'a Segment>) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut insert = tx.prepare_cached(&format!(
                "INSERT OR REPLACE INTO segment ({COLUMNS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
            ))?;
            for s in segments {
                insert.execute(params![
                    s.camera,
                    s.start_ms,
                    s.duration_ms,
                    s.media_start,
                    s.media_duration,
                    s.bytes,
                    s.init_len,
                    s.key,
                    s.done,
                    s.lost_packets,
                    s.codec,
                    s.width,
                    s.height,
                    s.damage.map(|d| d.0),
                    s.damage.map(|d| d.1),
                ])?;
            }
        }
        tx.commit()
    }

    pub fn remove(&mut self, segments: &[Segment]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut delete =
                tx.prepare_cached("DELETE FROM segment WHERE camera = ? AND start_ms = ?")?;
            for s in segments {
                delete.execute(params![s.camera, s.start_ms])?;
            }
        }
        tx.commit()
    }

    fn select(&self, rest: &str, params: impl rusqlite::Params) -> Result<Vec<Segment>> {
        self.conn
            .prepare_cached(&format!("SELECT {COLUMNS} FROM segment {rest}"))?
            .query_map(params, segment)?
            .collect()
    }

    pub fn get(&self, camera: &str, start_ms: i64) -> Result<Option<Segment>> {
        Ok(self
            .select(
                "WHERE camera = ? AND start_ms = ?",
                params![camera, start_ms],
            )?
            .pop())
    }

    /// Segments that overlap the given time, oldest first.
    pub fn between(&self, camera: &str, from_ms: i64, to_ms: i64) -> Result<Vec<Segment>> {
        self.select(
            "WHERE camera = ?1 AND start_ms > ?2 - ?4 AND start_ms < ?3 \
             AND start_ms + duration_ms > ?2 ORDER BY start_ms",
            // Twice the limit, because a segment may exceed it a little.
            params![camera, from_ms, to_ms, 2 * MAX_SEGMENT_MS],
        )
    }

    /// Segments whose name lies in the given range, for comparison with files.
    pub fn starting_between(
        &self,
        camera: &str,
        from: i64,
        to: i64,
        limit: u32,
    ) -> Result<Vec<Segment>> {
        self.select(
            "WHERE camera = ? AND start_ms >= ? AND start_ms < ? ORDER BY start_ms LIMIT ?",
            params![camera, from, to, limit],
        )
    }

    /// Like [`Self::between`], but starting where a decoder can start: earlier
    /// segments are added as long as they are connected.
    pub fn playable(&self, camera: &str, from_ms: i64, to_ms: i64) -> Result<Vec<Segment>> {
        let mut list = self.between(camera, from_ms, to_ms)?;
        let mut earlier = Vec::new();
        while let Some(first) = earlier.last().or(list.first()) {
            if first.key {
                break;
            }
            let previous = self
                .select(
                    "WHERE camera = ? AND start_ms < ? ORDER BY start_ms DESC LIMIT 1",
                    params![camera, first.start_ms],
                )?
                .pop();
            match previous {
                Some(p) if p.continues_in(first) => earlier.push(p),
                _ => break,
            }
        }
        earlier.reverse();
        earlier.append(&mut list);
        Ok(earlier)
    }

    /// Oldest finished segments, optionally of one camera or before some time.
    pub fn oldest(
        &self,
        camera: Option<&str>,
        before_ms: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Segment>> {
        self.oldest_since(camera, i64::MIN, before_ms.unwrap_or(i64::MAX), limit)
    }

    /// The same, but not the ones that begin before `from_ms`.
    pub fn oldest_since(
        &self,
        camera: Option<&str>,
        from_ms: i64,
        before_ms: i64,
        limit: u32,
    ) -> Result<Vec<Segment>> {
        match camera {
            Some(c) => self.select(
                "WHERE camera = ? AND start_ms >= ? AND start_ms < ? AND done \
                 ORDER BY start_ms LIMIT ?",
                params![c, from_ms, before_ms, limit],
            ),
            None => self.select(
                "WHERE start_ms >= ? AND start_ms < ? AND done ORDER BY start_ms LIMIT ?",
                params![from_ms, before_ms, limit],
            ),
        }
    }

    /// Segments that were being written when the process ended.
    pub fn unfinished(&self) -> Result<Vec<Segment>> {
        self.select("WHERE done = 0", [])
    }

    pub fn latest(&self, camera: &str, limit: u32) -> Result<Vec<Segment>> {
        self.select(
            "WHERE camera = ? ORDER BY start_ms DESC LIMIT ?",
            params![camera, limit],
        )
    }

    /// The last segment of all cameras that begins before this.
    pub fn latest_before(&self, ms: i64) -> Result<Option<Segment>> {
        let rest = "WHERE start_ms < ? ORDER BY start_ms DESC LIMIT 1";
        Ok(self.select(rest, [ms])?.pop())
    }

    /// When the latest one ended. Works before an upgrade as well, so it asks only for
    /// what was there from the beginning.
    pub fn latest_end_before(&self, ms: i64) -> Result<Option<i64>> {
        let sql = "SELECT start_ms + duration_ms FROM segment \
                   WHERE start_ms < ? ORDER BY start_ms DESC LIMIT 1";
        let mut statement = self.conn.prepare_cached(sql)?;
        statement.query_row([ms], |r| r.get(0)).optional()
    }

    /// All cameras that have segments. One step in the index for each.
    pub fn cameras(&self) -> Result<Vec<String>> {
        let sql = "SELECT camera FROM segment WHERE camera > ? ORDER BY camera LIMIT 1";
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut found: Vec<String> = Vec::new();
        loop {
            let last = found.last().map_or("", String::as_str);
            let next = statement.query_row([last], |r| r.get(0)).optional()?;
            let Some(next) = next else { return Ok(found) };
            found.push(next);
        }
    }

    pub fn total_bytes(&self) -> Result<i64> {
        let sql = "SELECT COALESCE(SUM(bytes), 0) FROM segment";
        self.conn.query_row(sql, [], |r| r.get(0))
    }

    /// Reads the whole index, which is not something for every second.
    pub fn usage(&self, since_ms: i64) -> Result<Vec<Usage>> {
        // In the order of the primary key, so nothing has to be sorted.
        let sql = "SELECT camera, SUM(bytes), SUM(IIF(start_ms >= ?1, bytes, 0)), \
                   SUM(IIF(start_ms >= ?1, duration_ms, 0)), MIN(start_ms) \
                   FROM segment GROUP BY camera ORDER BY camera";
        self.conn
            .prepare_cached(sql)?
            .query_map([since_ms], |r| {
                Ok(Usage {
                    camera: r.get(0)?,
                    bytes: r.get(1)?,
                    recent_bytes: r.get(2)?,
                    recent_ms: r.get(3)?,
                    oldest_ms: r.get(4)?,
                })
            })?
            .collect()
    }

    /// Packets of a camera that never came, in files begun since then.
    pub fn lost(&self, camera: &str, since_ms: i64) -> Result<i64> {
        let sql = "SELECT IFNULL(SUM(lost_packets), 0) FROM segment \
                   WHERE camera = ? AND start_ms >= ?";
        self.conn
            .prepare_cached(sql)?
            .query_row(params![camera, since_ms], |r| r.get(0))
    }

    /// The same in steps of time, as pairs of the number of the step and the packets.
    /// Steps without a loss are left out.
    pub fn lost_by(&self, camera: &str, since_ms: i64, step_ms: i64) -> Result<Vec<(i64, i64)>> {
        let sql = "SELECT (start_ms - ?2) / ?3 AS step, SUM(lost_packets) FROM segment \
                   WHERE camera = ?1 AND start_ms >= ?2 AND lost_packets > 0 \
                   GROUP BY step ORDER BY step";
        self.conn
            .prepare_cached(sql)?
            .query_map(params![camera, since_ms, step_ms], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect()
    }

    fn save_status_row(&self, name: &str, status: &impl Serialize) -> Result<()> {
        let json = serde_json::to_string(status)
            .map_err(|e| Error::ToSqlConversionFailure(Box::new(e)))?;
        self.conn
            .prepare_cached("INSERT OR REPLACE INTO status (name, json) VALUES (?, ?)")?
            .execute(params![name, json])?;
        Ok(())
    }

    /// Replaces the status of everything, so removed cameras disappear.
    pub fn save_status(
        &mut self,
        recorder: &RecorderStatus,
        cameras: &[(String, CameraStatus)],
    ) -> Result<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| {
            self.conn.execute("DELETE FROM status", [])?;
            self.save_status_row(RECORDER, recorder)?;
            for (name, status) in cameras {
                self.save_status_row(name, status)?;
            }
            self.conn.execute_batch("COMMIT")
        })();
        if result.is_err() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        result
    }

    fn status<T: for<'a> Deserialize<'a> + Default>(&self, name: &str) -> Result<Option<T>> {
        let json: Option<String> = self
            .conn
            .prepare_cached("SELECT json FROM status WHERE name = ?")?
            .query_row([name], |r| r.get(0))
            .optional()?;
        // Written by another version of the program: better nothing than an error.
        Ok(json.map(|j| serde_json::from_str(&j).unwrap_or_default()))
    }

    pub fn camera_status(&self, camera: &str) -> Result<Option<CameraStatus>> {
        self.status(camera)
    }

    pub fn recorder_status(&self) -> Result<Option<RecorderStatus>> {
        self.status(RECORDER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(camera: &str, start_s: i64, media_s: i64, key: bool) -> Segment {
        Segment {
            camera: camera.into(),
            start_ms: start_s * 1000,
            duration_ms: 10_000,
            media_start: media_s * TICKS_PER_S,
            media_duration: 10 * TICKS_PER_S,
            bytes: 100,
            init_len: 10,
            key,
            done: true,
            codec: "avc1".into(),
            ..Segment::default()
        }
    }

    fn index(segments: &[Segment]) -> (tempfile::TempDir, Index) {
        let dir = tempfile::tempdir().unwrap();
        let mut index = Index::open(&dir.path().join("i.db")).unwrap();
        index.save(segments).unwrap();
        (dir, index)
    }

    fn starts(list: &[Segment]) -> Vec<i64> {
        list.iter().map(|s| s.start_ms / 1000).collect()
    }

    #[test]
    fn a_copy_is_of_one_moment_while_others_write() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.db"), dir.path().join("b.db"));
        let sql = "CREATE TABLE t (a INTEGER, b BLOB); CREATE TABLE u (a INTEGER)";
        let db = open(&from, &[sql]).unwrap();
        let add = |n: i64| {
            // Always the same number in both.
            let sql = "BEGIN; INSERT INTO t VALUES (1, randomblob(4000)); INSERT INTO u VALUES (1); COMMIT";
            (0..n).for_each(|_| db.execute_batch(sql).unwrap());
        };
        add(2000);
        std::fs::write(&to, "an older copy").unwrap();
        let copied = std::thread::scope(|s| {
            // About a second.
            let copy = s.spawn(|| copy(&from, &to, 8_000_000));
            let begun = Instant::now();
            let mut added = 0;
            while !copy.is_finished() {
                add(1);
                added += 1;
            }
            assert!(
                added > 10 && begun.elapsed() > Duration::from_millis(500),
                "{added}"
            );
            copy.join().unwrap()
        });
        copied.unwrap();
        let copy = open_read_only(&to).unwrap();
        let count = |table: &str| -> i64 {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            copy.query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        assert!((2000..2100).contains(&count("t")), "{}", count("t"));
        assert_eq!(count("t"), count("u"));
        let well: String = copy
            .pragma_query_value(None, "integrity_check", |r| r.get(0))
            .unwrap();
        assert_eq!((well.as_str(), version(&copy).unwrap()), ("ok", 1));
        let mode = std::os::unix::fs::PermissionsExt::mode(&to.metadata().unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
        assert!(!dir.path().join("b.part").exists());

        // So does one of which a part cannot be used any more.
        let good = std::fs::read(&to).unwrap();
        let mut broken = good.clone();
        broken[4096 * 3..4096 * 5].fill(0x55);
        let bad = dir.path().join("bad.db");
        std::fs::write(&bad, broken).unwrap();
        let problem = super::copy(&bad, &to, 80_000_000).unwrap_err();
        assert!(problem.to_string().contains("damaged"), "{problem}");
        assert_eq!(std::fs::read(&to).unwrap(), good);

        // Something that is no database leaves the older copy as it is.
        std::fs::write(&from, vec![7; 9000]).unwrap();
        let _ = std::fs::remove_file(dir.path().join("a.db-wal"));
        let _ = std::fs::remove_file(dir.path().join("a.db-shm"));
        assert!(super::copy(&from, &to, 8_000_000).is_err());
        assert!(open_read_only(&to).is_ok() && !dir.path().join("b.part").exists());
    }

    #[test]
    fn path_and_name_belong_together() {
        let p = path(Path::new("/rec"), "gate", 1_709_164_800_123);
        assert_eq!(p, Path::new("/rec/gate/2024-02-29/00/1709164800123.mp4"));
        assert_eq!(start_from_path(&p), Some(1_709_164_800_123));
        assert_eq!(start_from_path(Path::new("x.mp4")), None);
    }

    #[test]
    fn needs_no_temporary_files() {
        let (dir, i) = index(&[]);
        let read = open_read_only(&dir.path().join("i.db")).unwrap();
        for conn in [&i.conn, &read] {
            let place: i64 = conn
                .pragma_query_value(None, "temp_store", |r| r.get(0))
                .unwrap();
            assert_eq!(place, 2);
        }
    }

    #[test]
    fn finds_segments_by_time() {
        let (_dir, i) = index(&[
            seg("a", 100, 0, true),
            seg("a", 110, 10, true),
            seg("b", 110, 0, true),
            seg("a", 130, 0, true),
        ]);
        assert_eq!(
            starts(&i.between("a", 109_000, 130_000).unwrap()),
            [100, 110]
        );
        assert_eq!(
            starts(&i.between("a", 110_000, 131_000).unwrap()),
            [110, 130]
        );
        assert_eq!(starts(&i.oldest(None, None, 3).unwrap()), [100, 110, 110]);
        assert_eq!(
            starts(&i.oldest(Some("a"), Some(120_000), 9).unwrap()),
            [100, 110]
        );
        assert_eq!(i.total_bytes().unwrap(), 400);
        let usage = |camera: &str, bytes, recent_bytes, recent_ms, oldest_ms| Usage {
            camera: camera.into(),
            bytes,
            recent_bytes,
            recent_ms,
            oldest_ms,
        };
        assert_eq!(
            i.usage(110_000).unwrap(),
            [
                usage("a", 300, 200, 20_000, 100_000),
                usage("b", 100, 100, 10_000, 110_000)
            ]
        );
    }

    #[test]
    fn counts_what_was_lost_lately() {
        let lost = |start_s, lost_packets| Segment {
            lost_packets,
            ..seg("a", start_s, 0, true)
        };
        let (_dir, i) = index(&[lost(100, 7), lost(110, 20), lost(120, 3)]);
        assert_eq!(i.lost("a", 110_000).unwrap(), 23);
        assert_eq!(i.lost("b", 0).unwrap(), 0);
        let steps = |since_ms| i.lost_by("a", since_ms, 20_000).unwrap();
        assert_eq!(steps(100_000), [(0, 27), (1, 3)]);
        assert_eq!(steps(60_000), [(2, 27), (3, 3)]);
        assert_eq!(i.lost_by("b", 0, 20_000).unwrap(), []);
    }

    #[test]
    fn an_older_index_does_not_know_when_something_was_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("i.db");
        let old = open(&path, &MIGRATIONS[..1]).unwrap();
        old.execute_batch(
            "INSERT INTO segment VALUES ('a', 1000, 500, 0, 9, 9, 1, 1, 1, 7, 'avc1', 2, 2);
             INSERT INTO segment VALUES ('a', 1500, 500, 0, 9, 9, 1, 1, 1, 0, 'avc1', 2, 2);",
        )
        .unwrap();
        drop(old);
        let mut i = Index::open(&path).unwrap();
        let damaged = |i: &Index| -> Vec<_> {
            let list = i.between("a", 0, 9000).unwrap();
            list.iter().map(Segment::damaged).collect()
        };
        assert_eq!(damaged(&i), [Some((1000, 1500)), None]);
        let mut known = i.get("a", 1000).unwrap().unwrap();
        known.damage = Some((100, 300));
        i.save([&known]).unwrap();
        assert_eq!(damaged(&i), [Some((1100, 1300)), None]);
        known.damage = Some((0, 0));
        i.save([&known]).unwrap();
        assert_eq!(damaged(&i), [None, None]);
    }

    #[test]
    fn playback_starts_at_the_keyframe_before_the_requested_time() {
        let (_dir, i) = index(&[
            seg("a", 90, 0, false),
            seg("a", 100, 10, true),
            seg("a", 110, 20, false),
            seg("a", 120, 30, false),
            seg("a", 200, 0, false),
        ]);
        assert_eq!(
            starts(&i.playable("a", 125_000, 126_000).unwrap()),
            [100, 110, 120]
        );
        // Another connection: what came before does not help the decoder.
        assert_eq!(starts(&i.playable("a", 200_000, 201_000).unwrap()), [200]);
        assert_eq!(
            starts(&i.playable("a", 300_000, 301_000).unwrap()),
            [0i64; 0]
        );
    }

    #[test]
    fn saving_again_updates_the_segment() {
        let mut s = seg("a", 100, 0, true);
        s.done = false;
        let (_dir, mut i) = index(std::slice::from_ref(&s));
        assert_eq!(i.unfinished().unwrap(), [s.clone()]);
        s.bytes = 200;
        s.done = true;
        i.save([&s]).unwrap();
        assert_eq!(i.unfinished().unwrap(), []);
        assert_eq!(i.get("a", 100_000).unwrap(), Some(s.clone()));
        i.remove(&[s]).unwrap();
        assert_eq!(i.total_bytes().unwrap(), 0);
    }

    #[test]
    fn readers_see_status_while_the_writer_is_open() {
        let (dir, mut i) = index(&[]);
        let reader = Index::open_read_only(&dir.path().join("i.db")).unwrap();
        let recorder = RecorderStatus {
            heartbeat_ms: 5,
            ..Default::default()
        };
        let camera = CameraStatus {
            frames: 7,
            ..Default::default()
        };
        i.save_status(&recorder, &[("a".into(), camera.clone())])
            .unwrap();
        assert_eq!(reader.recorder_status().unwrap(), Some(recorder.clone()));
        assert_eq!(reader.camera_status("a").unwrap(), Some(camera));
        i.save_status(&recorder, &[]).unwrap();
        assert_eq!(reader.camera_status("a").unwrap(), None);
        assert!(reader.conn.execute("DELETE FROM status", []).is_err());
    }

    #[test]
    fn detects_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("i.db");
        std::fs::write(&file, vec![0x55; 8192]).unwrap();
        let error = Index::open(&file).err().unwrap();
        assert!(Index::is_corrupt(&error), "{error}");
        let missing = Index::open_read_only(&dir.path().join("none.db"))
            .err()
            .unwrap();
        assert!(!Index::is_corrupt(&missing));
    }

    #[test]
    fn an_update_leaves_a_copy_that_the_program_before_can_use() {
        let dir = tempfile::tempdir().unwrap();
        let (path, copy) = (
            dir.path().join("i.db"),
            dir.path().join("i.before-update.db"),
        );
        let before = &MIGRATIONS[..1];
        let old = open(&path, before).unwrap();
        assert!(!copy.exists(), "a new database has nothing to keep");
        old.execute_batch(
            "INSERT INTO segment VALUES ('a', 1000, 500, 0, 9, 9, 1, 1, 1, 7, 'avc1', 2, 2)",
        )
        .unwrap();
        drop(old);
        drop(Index::open(&path).unwrap());
        assert!(open(&path, before).is_err());
        let count = |c: &Connection| -> i64 {
            c.query_row("SELECT count(*) FROM segment", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count(&open(&copy, before).unwrap()), 1);
        assert!(!dir.path().join("i.before-update.part").exists());
        // The next start is no update.
        drop(Index::open(&path).unwrap());
        assert!(copy.exists());
        let long_ago = std::time::SystemTime::now() - KEEP_COPY - Duration::from_secs(9);
        let file = std::fs::File::options().write(true).open(&copy).unwrap();
        file.set_modified(long_ago).unwrap();
        drop(Index::open(&path).unwrap());
        assert!(!copy.exists());
    }

    #[test]
    fn a_failed_update_changes_nothing_and_keeps_the_good_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("i.db");
        let one = "CREATE TABLE a (x)";
        drop(open(&path, &[one]).unwrap());
        assert!(open(&path, &[one, "CREATE TABLE b (x)", "nonsense"]).is_err());
        for file in ["i.db", "i.before-update.db"] {
            let conn = open_read_only(&dir.path().join(file)).unwrap();
            assert_eq!(version(&conn).unwrap(), 1, "{file}");
            assert!(conn.prepare("SELECT * FROM b").is_err(), "{file}");
        }
    }

    #[test]
    fn threads_that_open_it_at_once_upgrade_it_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("i.db");
        drop(open(&path, &MIGRATIONS[..1]).unwrap());
        assert!(Index::is_of_an_older_version(&path));
        let old = Index::open_read_only(&path).unwrap();
        assert_eq!(old.latest_end_before(i64::MAX).unwrap(), None);
        drop(old);
        std::thread::scope(|s| {
            let all: Vec<_> = (0..4).map(|_| s.spawn(|| Index::open(&path))).collect();
            for one in all {
                assert!(one.join().unwrap().is_ok());
            }
        });
        assert!(!Index::is_of_an_older_version(&path));
        assert!(!Index::is_of_an_older_version(&dir.path().join("none.db")));
    }

    #[test]
    fn a_copy_leaves_space_for_the_rest() {
        assert!(fits(1000, 4000));
        assert!(!fits(1000, 2000));
    }

    #[test]
    fn refuses_a_database_from_the_future() {
        let (dir, i) = index(&[]);
        i.conn.pragma_update(None, "user_version", 99).unwrap();
        drop(i);
        assert!(Index::open(&dir.path().join("i.db")).is_err());
    }
}
