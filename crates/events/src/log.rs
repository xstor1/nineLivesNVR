//! Who has done what, `log.db`. Only the web server writes to it.

use std::path::Path;

use rusqlite::TransactionBehavior::Immediate;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde::Serialize;

use crate::Result;

/// Of one kind. Whoever guesses passwords must not push out what others have done.
const MOST: u32 = 20_000;

const MIGRATIONS: &[&str] = &["
    CREATE TABLE entry (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,
        -- The first and the last time of the same thing.
        start_ms INTEGER NOT NULL,
        last_ms  INTEGER NOT NULL,
        times    INTEGER NOT NULL,
        -- The person or the program, if it is known.
        who      TEXT,
        program  INTEGER NOT NULL,
        device   TEXT,
        kind     TEXT    NOT NULL,
        what     TEXT    NOT NULL,
        about    TEXT    NOT NULL,
        -- Names, as JSON.
        cameras  TEXT    NOT NULL,
        -- Of the recording it was about.
        from_ms  INTEGER,
        to_ms    INTEGER
    );
    CREATE INDEX entry_by_kind ON entry (kind, id);
    CREATE INDEX entry_by_time ON entry (last_ms);
"];

const COLUMNS: &str = "id, start_ms, last_ms, times, who, program, device, kind, what, about, cameras, from_ms, to_ms";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Deed {
    Login,
    /// A wrong name or password.
    Refused,
    /// Live video.
    Live,
    /// A recording was watched.
    Watched,
    /// A part of a recording was taken along.
    Saved,
    Changed,
}

impl Deed {
    pub const ALL: [Self; 6] = [
        Self::Login,
        Self::Refused,
        Self::Live,
        Self::Watched,
        Self::Saved,
        Self::Changed,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Refused => "refused",
            Self::Live => "live",
            Self::Watched => "watched",
            Self::Saved => "saved",
            Self::Changed => "changed",
        }
    }
    /// Somebody who looks at one camera after the other does one thing.
    fn is_watching(self) -> bool {
        matches!(self, Self::Live | Self::Watched)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Given by the database.
    pub id: i64,
    pub start_ms: i64,
    pub last_ms: i64,
    pub times: u32,
    pub who: Option<String>,
    pub program: bool,
    pub device: Option<String>,
    pub kind: Deed,
    /// What was changed, as the interface calls it.
    pub what: String,
    /// The name of what it was done to.
    pub about: String,
    pub cameras: Vec<String>,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
}

impl Entry {
    pub fn new(kind: Deed, at_ms: i64) -> Self {
        Self {
            id: 0,
            start_ms: at_ms,
            last_ms: at_ms,
            times: 1,
            who: None,
            program: false,
            device: None,
            kind,
            what: String::new(),
            about: String::new(),
            cameras: Vec::new(),
            from_ms: None,
            to_ms: None,
        }
    }
}

fn read(row: &Row) -> Result<Entry> {
    let kind: String = row.get(7)?;
    let cameras: String = row.get(10)?;
    Ok(Entry {
        id: row.get(0)?,
        start_ms: row.get(1)?,
        last_ms: row.get(2)?,
        times: row.get(3)?,
        who: row.get(4)?,
        program: row.get(5)?,
        device: row.get(6)?,
        kind: Deed::ALL
            .into_iter()
            .find(|d| d.name() == kind)
            .unwrap_or(Deed::Changed),
        what: row.get(8)?,
        about: row.get(9)?,
        cameras: serde_json::from_str(&cameras).unwrap_or_default(),
        from_ms: row.get(11)?,
        to_ms: row.get(12)?,
    })
}

pub struct Log {
    conn: Connection,
}

impl Log {
    pub fn open(path: &Path) -> Result<Self> {
        index::open(path, MIGRATIONS).map(|conn| Self { conn })
    }
    pub fn open_read_only(path: &Path) -> Result<Self> {
        index::open_read_only(path).map(|conn| Self { conn })
    }

    /// The same thing again, not more than `join_ms` later, only makes the entry before longer.
    pub fn add(&mut self, new: &Entry, join_ms: i64) -> Result<()> {
        let list = |cameras: &[String]| serde_json::to_string(cameras).unwrap_or_default();
        let (kind, cameras) = (new.kind.name(), list(&new.cameras));
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        let sql = format!(
            "SELECT {COLUMNS} FROM entry
             WHERE kind = ?1 AND who IS ?2 AND program = ?3 AND device IS ?4
               AND what = ?5 AND about = ?6 AND from_ms IS ?7 AND to_ms IS ?8
               AND last_ms BETWEEN ?9 AND ?10 AND (?11 OR cameras = ?12)
             ORDER BY id DESC LIMIT 1"
        );
        let same = params![
            kind,
            new.who,
            new.program,
            new.device,
            new.what,
            new.about,
            new.from_ms,
            new.to_ms,
            new.start_ms.saturating_sub(join_ms),
            // The clock may have been set back.
            new.last_ms.saturating_add(join_ms),
            new.kind.is_watching(),
            cameras,
        ];
        if let Some(mut before) = tx.query_row(&sql, same, read).optional()? {
            for camera in &new.cameras {
                if !before.cameras.contains(camera) {
                    before.cameras.push(camera.clone());
                }
            }
            tx.execute(
                "UPDATE entry SET last_ms = max(last_ms, ?2), times = ?3, cameras = ?4 WHERE id = ?1",
                params![
                    before.id,
                    new.last_ms,
                    before.times.saturating_add(new.times),
                    list(&before.cameras)
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO entry (start_ms, last_ms, times, who, program, device, kind, what,
                                    about, cameras, from_ms, to_ms)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    new.start_ms,
                    new.last_ms,
                    new.times,
                    new.who,
                    new.program,
                    new.device,
                    kind,
                    new.what,
                    new.about,
                    cameras,
                    new.from_ms,
                    new.to_ms
                ],
            )?;
            tx.execute(
                "DELETE FROM entry WHERE kind = ?1 AND id <=
                    (SELECT id FROM entry WHERE kind = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
                params![kind, MOST],
            )?;
        }
        tx.commit()
    }

    pub fn forget(&self, before_ms: i64) -> Result<usize> {
        let sql = "DELETE FROM entry WHERE last_ms < ?";
        self.conn.execute(sql, [before_ms])
    }

    /// The latest first, only those before the entry with this number. No kinds stand for all.
    pub fn list(&self, kinds: &[Deed], before: Option<i64>, most: usize) -> Result<Vec<Entry>> {
        let some = match kinds.len() {
            0 => String::new(),
            n => format!("AND kind IN (?{})", ", ?".repeat(n - 1)),
        };
        let sql =
            format!("SELECT {COLUMNS} FROM entry WHERE id < ? {some} ORDER BY id DESC LIMIT ?");
        let mut values = vec![Value::from(before.unwrap_or(i64::MAX))];
        values.extend(kinds.iter().map(|k| Value::from(k.name().to_owned())));
        values.push(i64::try_from(most).unwrap_or(i64::MAX).into());
        let mut statement = self.conn.prepare_cached(&sql)?;
        statement
            .query_map(params_from_iter(values), read)?
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    fn log() -> (tempfile::TempDir, Log) {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::open(&dir.path().join("log.db")).unwrap();
        (dir, log)
    }
    fn did(kind: Deed, minute: i64, camera: &str) -> Entry {
        Entry {
            who: Some("eva".into()),
            device: Some("10.0.0.5".into()),
            cameras: vec![camera.into()],
            ..Entry::new(kind, minute * MINUTE)
        }
    }

    #[test]
    fn an_evening_of_watching_is_one_entry() {
        let (_dir, mut log) = log();
        for (minute, camera) in [(0, "gate"), (10, "yard"), (35, "gate")] {
            log.add(&did(Deed::Watched, minute, camera), 30 * MINUTE)
                .unwrap();
        }
        let all = log.list(&[], None, 10).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].start_ms, all[0].last_ms), (0, 35 * MINUTE));
        assert_eq!((all[0].times, all[0].cameras.len()), (3, 2));
        // The next day, somebody else, another device, another thing.
        let other = [
            did(Deed::Watched, 1440, "gate"),
            Entry {
                who: None,
                ..did(Deed::Watched, 36, "gate")
            },
            Entry {
                device: None,
                ..did(Deed::Watched, 36, "gate")
            },
            did(Deed::Live, 36, "gate"),
        ];
        for entry in &other {
            log.add(entry, 30 * MINUTE).unwrap();
        }
        assert_eq!(log.list(&[], None, 10).unwrap().len(), 5);
        assert_eq!(log.list(&[Deed::Live], None, 10).unwrap().len(), 1);
    }

    #[test]
    fn what_was_done_to_two_cameras_are_two_entries() {
        let (_dir, mut log) = log();
        for camera in ["gate", "yard", "yard"] {
            log.add(&did(Deed::Changed, 1, camera), MINUTE).unwrap();
        }
        let all = log.list(&[], None, 10).unwrap();
        let shown: Vec<_> = all.iter().map(|e| (&*e.cameras[0], e.times)).collect();
        assert_eq!(shown, [("yard", 2), ("gate", 1)]);
        // Page by page.
        let next = log.list(&[], Some(all[0].id), 10).unwrap();
        assert_eq!(next, all[1..]);
    }

    #[test]
    fn whoever_guesses_passwords_does_not_push_out_the_rest() {
        let (_dir, mut log) = log();
        log.add(&did(Deed::Changed, 0, "gate"), 0).unwrap();
        for i in 0..i64::from(MOST) + 5 {
            log.add(&Entry::new(Deed::Refused, i * 2), 0).unwrap();
        }
        let count = |kind| log.list(&[kind], None, usize::MAX).unwrap().len();
        assert_eq!(count(Deed::Changed), 1);
        assert_eq!(count(Deed::Refused), MOST as usize);
    }

    #[test]
    fn old_entries_are_forgotten() {
        let (_dir, mut log) = log();
        for minute in [1, 100] {
            log.add(&did(Deed::Saved, minute, "gate"), 0).unwrap();
        }
        assert_eq!(log.forget(50 * MINUTE).unwrap(), 1);
        assert_eq!(log.list(&[], None, 10).unwrap()[0].start_ms, 100 * MINUTE);
    }
}
