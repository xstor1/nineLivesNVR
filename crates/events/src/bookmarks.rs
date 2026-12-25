//! Moments that people or other programs have marked, `bookmarks.db`.
//!
//! Only the web server writes to it. The recorder reads it, because a marked moment
//! is kept as long as an event.

use std::path::Path;

use rusqlite::TransactionBehavior::Immediate;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde::Serialize;

use crate::Result;

/// So that what lies in a period can be found by the start.
pub const LONGEST_BOOKMARK_MS: i64 = 86_400_000;

/// Of one source on one camera. A program that marks without end must not push out what others marked.
const MOST: u32 = 20_000;

const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE bookmark (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,
        camera   TEXT    NOT NULL,
        start_ms INTEGER NOT NULL,
        end_ms   INTEGER NOT NULL,
        text     TEXT    NOT NULL,
        -- The person or the program that marked it, if there are logins.
        source   TEXT
    );
    CREATE INDEX bookmark_by_camera ON bookmark (camera, start_ms);
    CREATE INDEX bookmark_by_time ON bookmark (start_ms);
    CREATE INDEX bookmark_by_source ON bookmark (source, id);
",
    // Cameras tell themselves, too. One that never stops must not push out the bell of another.
    "
    DROP INDEX bookmark_by_source;
    CREATE INDEX bookmark_by_source ON bookmark (source, camera, id);
",
];

const COLUMNS: &str = "id, camera, start_ms, end_ms, text, source";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Bookmark {
    /// Given by the database.
    pub id: i64,
    pub camera: String,
    pub start_ms: i64,
    /// The same as the start for a single moment.
    pub end_ms: i64,
    pub text: String,
    pub source: Option<String>,
}

fn read(row: &Row) -> Result<Bookmark> {
    Ok(Bookmark {
        id: row.get(0)?,
        camera: row.get(1)?,
        start_ms: row.get(2)?,
        end_ms: row.get(3)?,
        text: row.get(4)?,
        source: row.get(5)?,
    })
}

pub struct Bookmarks {
    conn: Connection,
}

impl Bookmarks {
    pub fn open(path: &Path) -> Result<Self> {
        index::open(path, MIGRATIONS).map(|conn| Self { conn })
    }
    pub fn open_read_only(path: &Path) -> Result<Self> {
        index::open_read_only(path).map(|conn| Self { conn })
    }

    /// Whether the file is damaged, not just unavailable.
    pub fn is_damaged(path: &Path) -> bool {
        let look = || {
            let db = Self::open_read_only(path)?;
            let sql = "PRAGMA quick_check(1)";
            db.conn.query_row(sql, [], |r| r.get::<_, String>(0))
        };
        match look() {
            Ok(answer) => answer != "ok",
            Err(e) => index::Index::is_corrupt(&e),
        }
    }

    /// Returns what is stored now, and whether it is a new one. The same text from the same source on the same
    /// camera, not more than `join_ms` away, makes the one before longer instead: a
    /// bell is pressed three times and a sensor reports again and again.
    pub fn add(&mut self, new: &Bookmark, join_ms: i64) -> Result<(Bookmark, bool)> {
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        let sql = format!(
            "SELECT {COLUMNS} FROM bookmark
             WHERE camera = ?1 AND text = ?2 AND source IS ?3
               AND start_ms BETWEEN ?4 AND ?5 AND end_ms >= ?6
               AND max(end_ms, ?7) - min(start_ms, ?8) <= ?9
             ORDER BY start_ms DESC LIMIT 1"
        );
        let near = params![
            new.camera,
            new.text,
            new.source,
            new.start_ms - LONGEST_BOOKMARK_MS - join_ms,
            new.end_ms + join_ms,
            new.start_ms - join_ms,
            new.end_ms,
            new.start_ms,
            LONGEST_BOOKMARK_MS,
        ];
        let before = tx.query_row(&sql, near, read).optional()?;
        let new_one = before.is_none();
        let stored = if let Some(mut stored) = before {
            stored.start_ms = stored.start_ms.min(new.start_ms);
            stored.end_ms = stored.end_ms.max(new.end_ms);
            tx.execute(
                "UPDATE bookmark SET start_ms = ?2, end_ms = ?3 WHERE id = ?1",
                params![stored.id, stored.start_ms, stored.end_ms],
            )?;
            stored
        } else {
            tx.execute(
                "INSERT INTO bookmark (camera, start_ms, end_ms, text, source)
                 VALUES (?, ?, ?, ?, ?)",
                params![new.camera, new.start_ms, new.end_ms, new.text, new.source],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "DELETE FROM bookmark WHERE source IS ?1 AND camera = ?2 AND id <=
                    (SELECT id FROM bookmark WHERE source IS ?1 AND camera = ?2
                     ORDER BY id DESC LIMIT 1 OFFSET ?3)",
                params![new.source, new.camera, MOST],
            )?;
            Bookmark { id, ..new.clone() }
        };
        tx.commit()?;
        Ok((stored, new_one))
    }

    pub fn get(&self, id: i64) -> Result<Option<Bookmark>> {
        let sql = format!("SELECT {COLUMNS} FROM bookmark WHERE id = ?");
        self.conn.query_row(&sql, [id], read).optional()
    }

    pub fn remove(&self, id: i64) -> Result<bool> {
        let sql = "DELETE FROM bookmark WHERE id = ?";
        Ok(self.conn.execute(sql, [id])? > 0)
    }

    /// Those that touch a period, the latest first. No cameras stand for all.
    pub fn list(
        &self,
        cameras: &[String],
        from_ms: i64,
        to_ms: i64,
        most: usize,
    ) -> Result<Vec<Bookmark>> {
        let some = match cameras.len() {
            0 => String::new(),
            n => format!("AND camera IN (?{})", ", ?".repeat(n - 1)),
        };
        let sql = format!(
            "SELECT {COLUMNS} FROM bookmark
             WHERE start_ms >= ? AND start_ms < ? AND end_ms >= ? {some}
             ORDER BY start_ms DESC, id DESC LIMIT ?"
        );
        let times = [from_ms.saturating_sub(LONGEST_BOOKMARK_MS), to_ms, from_ms];
        let mut values: Vec<Value> = times.map(Value::from).into();
        values.extend(cameras.iter().cloned().map(Value::from));
        values.push(i64::try_from(most).unwrap_or(i64::MAX).into());
        let mut statement = self.conn.prepare_cached(&sql)?;
        statement
            .query_map(params_from_iter(values), read)?
            .collect()
    }

    /// Only the times, ordered by the start.
    pub fn times(&self, camera: &str, from_ms: i64, to_ms: i64) -> Result<Vec<(i64, i64)>> {
        let sql = "SELECT start_ms, end_ms FROM bookmark
                   WHERE camera = ?1 AND start_ms >= ?2 AND start_ms < ?3 AND end_ms >= ?4
                   ORDER BY start_ms";
        let mut statement = self.conn.prepare_cached(sql)?;
        let earliest = from_ms.saturating_sub(LONGEST_BOOKMARK_MS);
        let found = statement.query_map(params![camera, earliest, to_ms, from_ms], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        found.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start_ms: i64, end_ms: i64, text: &str, source: Option<&str>) -> Bookmark {
        Bookmark {
            camera: "gate".into(),
            start_ms,
            end_ms,
            text: text.into(),
            source: source.map(Into::into),
            ..Bookmark::default()
        }
    }

    #[test]
    fn a_bell_that_is_pressed_again_is_one_bookmark() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Bookmarks::open(&dir.path().join("bookmarks.db")).unwrap();
        let bell = Some("bell");
        let (first, new) = db.add(&at(100_000, 100_000, "Bell", bell), 30_000).unwrap();
        assert!(new);
        let (again, new) = db.add(&at(125_000, 126_000, "Bell", bell), 30_000).unwrap();
        assert!(!new);
        assert_eq!(
            (again.id, again.start_ms, again.end_ms),
            (first.id, 100_000, 126_000)
        );
        // It was reported late.
        let early = db.add(&at(90_000, 91_000, "Bell", bell), 30_000).unwrap().0;
        assert_eq!(
            (early.id, early.start_ms, early.end_ms),
            (first.id, 90_000, 126_000)
        );
        let others = [
            at(126_000, 126_000, "Door", bell),
            at(126_000, 126_000, "Bell", None),
            at(156_001, 156_001, "Bell", bell),
            Bookmark {
                camera: "yard".into(),
                ..at(126_000, 126_000, "Bell", bell)
            },
        ];
        for other in &others {
            assert_ne!(db.add(other, 30_000).unwrap().0.id, first.id, "{other:?}");
        }
        // A sensor that never rests makes one for each day, not one without an end.
        let mut ids = std::collections::BTreeSet::new();
        for i in 0..5000 {
            let ms = 1_000_000 + i * 20_000;
            let b = db.add(&at(ms, ms, "Motion", bell), 30_000).unwrap().0;
            assert!(b.end_ms - b.start_ms <= LONGEST_BOOKMARK_MS);
            ids.insert(b.id);
        }
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn bookmarks_are_found_by_time_and_camera() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.db");
        let mut db = Bookmarks::open(&path).unwrap();
        let long = db
            .add(&at(1000, 1000 + LONGEST_BOOKMARK_MS, "long", None), 0)
            .unwrap()
            .0;
        let moment = db.add(&at(5000, 5000, "moment", Some("eva")), 0).unwrap().0;
        let yard = Bookmark {
            camera: "yard".into(),
            ..at(6000, 6000, "", None)
        };
        let yard = db.add(&yard, 0).unwrap().0;
        let reader = Bookmarks::open_read_only(&path).unwrap();
        let ids = |cameras: &[&str], from, to| -> Vec<i64> {
            let cameras: Vec<_> = cameras.iter().map(|c| (*c).to_owned()).collect();
            let found = reader.list(&cameras, from, to, 10).unwrap();
            found.iter().map(|b| b.id).collect()
        };
        assert_eq!(ids(&[], 0, 10_000), [yard.id, moment.id, long.id]);
        assert_eq!(ids(&["gate"], 5000, 5001), [moment.id, long.id]);
        assert_eq!(ids(&["gate", "yard"], 5001, 6000), [long.id]);
        assert_eq!(ids(&["yard"], 6000, 7000), [yard.id]);
        assert_eq!(ids(&["none"], 0, 10_000), [0; 0]);
        assert_eq!(reader.list(&[], 0, 10_000, 1).unwrap(), [yard]);
        assert_eq!(
            reader.times("gate", 5000, 5001).unwrap(),
            [(1000, 1000 + LONGEST_BOOKMARK_MS), (5000, 5000)]
        );
        assert_eq!(reader.get(moment.id).unwrap(), Some(moment.clone()));
        assert!(db.remove(moment.id).unwrap());
        assert!(!db.remove(moment.id).unwrap());
        assert_eq!(reader.get(moment.id).unwrap(), None);
    }

    #[test]
    fn a_program_without_end_pushes_out_only_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Bookmarks::open(&dir.path().join("bookmarks.db")).unwrap();
        let mine = db.add(&at(1, 1, "mine", None), 0).unwrap().0;
        let elsewhere = Bookmark {
            camera: "door".into(),
            ..at(3, 3, "Bell", Some("loud"))
        };
        let elsewhere = db.add(&elsewhere, 0).unwrap().0;
        let first = db.add(&at(2, 2, "x", Some("loud")), 0).unwrap().0;
        db.conn
            .execute_batch(&format!(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {})
                 INSERT INTO bookmark (camera, start_ms, end_ms, text, source)
                 SELECT 'gate', i + 10, i + 10, 'x', 'loud' FROM n",
                MOST - 1
            ))
            .unwrap();
        assert!(db.get(first.id).unwrap().is_some());
        db.add(&at(9_000_000, 9_000_000, "x", Some("loud")), 0)
            .unwrap();
        assert!(db.get(first.id).unwrap().is_none());
        assert!(db.get(elsewhere.id).unwrap().is_some());
        assert!(db.get(mine.id).unwrap().is_some());
        let sql = "SELECT count(*) FROM bookmark";
        let count: u32 = db.conn.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(count, MOST + 2);
    }
}
