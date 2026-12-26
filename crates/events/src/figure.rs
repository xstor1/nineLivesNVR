//! What people look like from head to foot, for finding the same person again.
//!
//! A model of its own makes these numbers from the recording once an event is over.
//! They only help to put similar events in order, see [`Events::alike`].

use rusqlite::TransactionBehavior::Immediate;
use rusqlite::{OptionalExtension, params};

use crate::search::pack;
use crate::{Event, Events, Result, event, read};

impl Events {
    /// Numbers of different models cannot be compared. After a change all are made
    /// again as far as there are recordings.
    pub fn use_figures(&mut self, model: &str) -> Result<bool> {
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        let same = "SELECT EXISTS (SELECT 1 FROM figure_model WHERE name = ?)";
        if tx.query_row(same, [model], |r| r.get(0))? {
            return Ok(false);
        }
        tx.execute_batch("DELETE FROM figure_model; DELETE FROM figure; DELETE FROM figured;")?;
        tx.execute("INSERT INTO figure_model VALUES (?)", [model])?;
        tx.commit()?;
        Ok(true)
    }

    /// The newest person nobody has looked at yet, of the events that began after
    /// `since` and were over before `before`.
    pub fn unfigured(&self, since: i64, before: i64) -> Result<Option<Event>> {
        let sql = format!(
            "SELECT {} FROM event WHERE object = 'person' AND start_ms > ? AND end_ms < ? \
             AND NOT EXISTS (SELECT 1 FROM figured WHERE figured.event = event.id) \
             ORDER BY start_ms DESC, id DESC LIMIT 1",
            read(true, true, true)
        );
        self.conn
            .prepare_cached(&sql)?
            .query_row([since, before], event)
            .optional()
    }

    /// Notes what the person looked like at some moments. Without any it is not tried again.
    pub fn figured(&mut self, event: i64, looks: &[(i64, Vec<f32>)]) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        // It may have been deleted in the meantime.
        let there = "SELECT EXISTS (SELECT 1 FROM event WHERE id = ?)";
        if !tx.query_row(there, [event], |r| r.get(0))? {
            return Ok(());
        }
        tx.execute("INSERT OR IGNORE INTO figured VALUES (?)", [event])?;
        for (ms, look) in looks {
            tx.execute(
                "INSERT OR REPLACE INTO figure (event, time_ms, data) VALUES (?, ?, ?)",
                params![event, ms, pack(look)],
            )?;
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use config::Object;

    use super::*;
    use crate::{Area, Change, Recognised};

    fn seen(id: i64, object: Object, end_ms: Option<i64>) -> Change {
        Change::Event(Event {
            id,
            camera: "gate".into(),
            object,
            start_ms: id * 1000,
            last_ms: id * 1000 + 500,
            end_ms,
            score: 0.8,
            best_ms: id * 1000,
            area: Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: Recognised::default(),
        })
    }

    #[test]
    fn everybody_is_looked_at_once_after_leaving() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("e.db")).unwrap();
        let changes = [
            seen(1, Object::Person, Some(1500)),
            seen(2, Object::Person, Some(2500)),
            seen(3, Object::Car, Some(3500)),
            seen(4, Object::Person, None),
            seen(5, Object::Person, Some(9000)),
        ];
        events.apply(&changes).unwrap();
        assert!(events.use_figures("one").unwrap());
        assert!(!events.use_figures("one").unwrap());
        let next = |e: &Events| e.unfigured(1000, 9000).unwrap().map(|e| e.id);
        assert_eq!(next(&events), Some(2), "no car, nobody who is still there");
        events.figured(2, &[(2100, vec![0.6, 0.8])]).unwrap();
        assert_eq!(next(&events), None, "the first is too old");
        assert_eq!(events.unfigured(0, 9000).unwrap().unwrap().id, 1);
        // Nothing could be seen, which is no reason to look for ever.
        events.figured(1, &[]).unwrap();
        assert_eq!(events.unfigured(0, 9000).unwrap(), None);
        // One that was deleted in the meantime leaves nothing behind.
        events.figured(77, &[(1, vec![1.0])]).unwrap();
        let count = |e: &Events, table: &str| -> i64 {
            let sql = format!("SELECT count(*) FROM {table}");
            e.conn.query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        assert_eq!(
            (count(&events, "figure"), count(&events, "figured")),
            (1, 2)
        );

        // With another model everything begins again.
        assert!(events.use_figures("two").unwrap());
        assert_eq!(next(&events), Some(2));
        events.figured(2, &[(2100, vec![0.6, 0.8])]).unwrap();
        events.forget_before(10_000, 100).unwrap();
        assert_eq!(
            (count(&events, "figure"), count(&events, "figured")),
            (0, 0)
        );
    }
}
