//! When cameras were watched and when something moved.
//!
//! The recorder needs it to decide which recordings are worth more than others.

use index::Result;
use rusqlite::params;

use crate::Events;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub camera: String,
    /// Otherwise it only says that somebody looked.
    pub motion: bool,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// What is known about some time of one camera, each list ordered by the start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Known {
    pub watched: Vec<(i64, i64)>,
    pub motion: Vec<(i64, i64)>,
    pub events: Vec<(i64, i64)>,
}

impl Events {
    fn knows_spans(&self) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'span')";
        self.conn
            .prepare_cached(sql)?
            .query_row([], |row| row.get(0))
    }

    /// Everything that overlaps this time.
    pub fn known(&self, camera: &str, from_ms: i64, to_ms: i64) -> Result<Known> {
        let read = |sql: &str, motion: Option<bool>| -> Result<Vec<(i64, i64)>> {
            let mut statement = self.conn.prepare_cached(sql)?;
            let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
            match motion {
                Some(m) => statement
                    .query_map(params![camera, from_ms, to_ms, m], row)?
                    .collect(),
                None => statement
                    .query_map(params![camera, from_ms, to_ms], row)?
                    .collect(),
            }
        };
        let spans = "SELECT start_ms, end_ms FROM span \
                     WHERE camera = ?1 AND motion = ?4 AND start_ms < ?3 AND end_ms >= ?2 \
                     ORDER BY start_ms";
        let events = "SELECT start_ms, last_ms FROM event \
                      WHERE camera = ?1 AND start_ms < ?3 AND last_ms >= ?2 ORDER BY start_ms";
        // The analysis brings the database up to date, but it may not run yet.
        let (watched, motion) = if self.knows_spans()? {
            (read(spans, Some(false))?, read(spans, Some(true))?)
        } else {
            Default::default()
        };
        Ok(Known {
            watched,
            motion,
            events: read(events, None)?,
        })
    }

    pub fn forget_spans_before(&self, time_ms: i64) -> Result<usize> {
        self.forget_movement_before(time_ms)?;
        self.conn
            .execute("DELETE FROM span WHERE end_ms < ?", [time_ms])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;

    #[test]
    fn spans_grow_and_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let span = |camera: &str, motion, start_ms, end_ms| {
            Change::Span(Span {
                camera: camera.into(),
                motion,
                start_ms,
                end_ms,
            })
        };
        events
            .apply(&[
                span("gate", false, 0, 50),
                span("gate", true, 10, 20),
                span("gate", true, 40, 45),
                span("yard", true, 10, 20),
            ])
            .unwrap();
        events.apply(&[span("gate", false, 0, 90)]).unwrap();
        let known = events.known("gate", 20, 40).unwrap();
        assert_eq!(known.watched, [(0, 90)]);
        assert_eq!(known.motion, [(10, 20)]);
        assert_eq!(events.forget_spans_before(30).unwrap(), 2);
        assert_eq!(events.known("gate", 0, 99).unwrap().motion, [(40, 45)]);
    }
}
