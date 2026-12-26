//! What has been copied, `copies.db`.

use std::path::Path;

use index::Result;
use rusqlite::{Connection, OptionalExtension, params};

const MIGRATIONS: &[&str] = &["
    -- One line: where the copies are, and up to when everything has been looked at.
    CREATE TABLE place (
        id         INTEGER PRIMARY KEY CHECK (id = 1),
        address    TEXT    NOT NULL,
        settled_ms INTEGER NOT NULL
    );
    CREATE TABLE copy (
        camera   TEXT    NOT NULL,
        start_ms INTEGER NOT NULL,
        bytes    INTEGER NOT NULL,
        PRIMARY KEY (camera, start_ms)
    ) WITHOUT ROWID;
    CREATE INDEX copy_by_time ON copy (start_ms);
"];

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        index::open(path, MIGRATIONS).map(|conn| Self { conn })
    }

    /// Up to when everything has been copied to this address. A new address begins now
    /// and with nothing.
    pub fn begin(&mut self, address: &str, now_ms: i64) -> Result<i64> {
        let known = self
            .conn
            .query_row("SELECT address, settled_ms FROM place", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((known, settled_ms)) = known
            && known == address
        {
            return Ok(settled_ms);
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM copy", [])?;
        tx.execute(
            "INSERT OR REPLACE INTO place (id, address, settled_ms) VALUES (1, ?, ?)",
            params![address, now_ms],
        )?;
        tx.commit()?;
        Ok(now_ms)
    }

    pub fn settle(&self, settled_ms: i64) -> Result<()> {
        let sql = "UPDATE place SET settled_ms = ?";
        self.conn.execute(sql, [settled_ms]).map(drop)
    }

    pub fn has(&self, camera: &str, start_ms: i64) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM copy WHERE camera = ? AND start_ms = ?)";
        let mut statement = self.conn.prepare_cached(sql)?;
        statement.query_row(params![camera, start_ms], |r| r.get(0))
    }

    pub fn add(&self, camera: &str, start_ms: i64, bytes: i64) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO copy (camera, start_ms, bytes) VALUES (?, ?, ?)";
        self.conn
            .execute(sql, params![camera, start_ms, bytes])
            .map(drop)
    }

    pub fn remove(&self, camera: &str, start_ms: i64) -> Result<()> {
        let sql = "DELETE FROM copy WHERE camera = ? AND start_ms = ?";
        self.conn.execute(sql, params![camera, start_ms]).map(drop)
    }

    /// The camera, the start and the size.
    pub fn oldest(&self, before_ms: i64, limit: u32) -> Result<Vec<(String, i64, i64)>> {
        let sql =
            "SELECT camera, start_ms, bytes FROM copy WHERE start_ms < ? ORDER BY start_ms LIMIT ?";
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(params![before_ms, limit], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect()
    }

    /// Other copies of this camera that begin in this time and have the same size.
    pub fn alike(
        &self,
        (camera, start_ms, bytes): (&str, i64, i64),
        near_ms: i64,
    ) -> Result<Vec<(String, i64, i64)>> {
        let sql = "SELECT camera, start_ms, bytes FROM copy
                   WHERE camera = ? AND start_ms BETWEEN ? AND ? AND start_ms <> ? AND bytes = ?";
        let mut statement = self.conn.prepare_cached(sql)?;
        let (from, to) = (start_ms - near_ms, start_ms + near_ms);
        let rows = statement.query_map(params![camera, from, to, start_ms, bytes], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect()
    }

    pub fn any_between(&self, camera: &str, from_ms: i64, to_ms: i64) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM copy
                   WHERE camera = ? AND start_ms >= ? AND start_ms < ?)";
        let mut statement = self.conn.prepare_cached(sql)?;
        statement.query_row(params![camera, from_ms, to_ms], |r| r.get(0))
    }

    /// Bytes of all copies, and the start of the oldest.
    pub fn sum(&self) -> Result<(i64, Option<i64>)> {
        let sql = "SELECT coalesce(sum(bytes), 0), min(start_ms) FROM copy";
        self.conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
    }
}
