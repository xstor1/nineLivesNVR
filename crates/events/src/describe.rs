//! What a language model says about events.
//!
//! Its pictures wait in the database until the event has ended and the model has
//! time, so nothing is lost by a restart of either.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use config::Object;

use crate::{Event, Events, Result, event, read};

/// Pictures waiting for the model. With about 15 kB each this is 300 MB.
pub const MOST_SIGHTS: u32 = 20_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Description {
    pub text: String,
    /// The model sees the object, too. If not, the detection was probably wrong.
    pub confirmed: bool,
}

/// Pictures of an event, in the order they were taken.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sights {
    pub best: Option<Vec<u8>>,
    pub object: Vec<Vec<u8>>,
    pub scene: Vec<Vec<u8>>,
}

impl Events {
    /// The newest event that has ended and waits for a description.
    pub fn undescribed(&self) -> Result<Option<(Event, Sights)>> {
        let sql = format!(
            "SELECT {} FROM event WHERE id = (SELECT max(sight.event) FROM sight \
             JOIN event e ON e.id = sight.event WHERE e.end_ms IS NOT NULL)",
            read(true, true, true)
        );
        let mut statement = self.conn.prepare_cached(&sql)?;
        let Some(event) = statement.query_row([], event).optional()? else {
            return Ok(None);
        };
        let mut sights = Sights {
            best: self.thumbnail(event.id)?,
            ..Sights::default()
        };
        let sql = "SELECT scene, jpeg FROM sight WHERE event = ? ORDER BY id";
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut rows = statement.query([event.id])?;
        while let Some(row) = rows.next()? {
            let list = if row.get(0)? {
                &mut sights.scene
            } else {
                &mut sights.object
            };
            list.push(row.get(1)?);
        }
        Ok(Some((event, sights)))
    }

    /// Stores what the model said and forgets the pictures. `None` gives the
    /// event up. `object` is what it really was, if the detection was wrong.
    pub fn described(
        &mut self,
        event: i64,
        description: Option<&Description>,
        object: Option<Object>,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM sight WHERE event = ?", [event])?;
        if let Some(d) = description {
            // The event may have been deleted in the meantime.
            tx.execute(
                "INSERT OR REPLACE INTO description (event, text, confirmed) \
                 SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM event WHERE id = ?1)",
                params![event, d.text, d.confirmed],
            )?;
        }
        if let Some(object) = object {
            let sql = "UPDATE event SET object = ? WHERE id = ?";
            tx.execute(sql, params![object.name(), event])?;
            crate::speed::only_vehicles(&tx, event)?;
        }
        tx.commit()
    }

    /// How many events wait for a description.
    pub fn undescribed_count(&self) -> Result<u32> {
        let sql = "SELECT count(DISTINCT event) FROM sight";
        self.conn.query_row(sql, [], |r| r.get(0))
    }

    /// Drops the oldest pictures if there are too many. Returns how many.
    pub fn limit_sights(&self, most: u32) -> Result<usize> {
        let sql = "DELETE FROM sight WHERE id <= \
                   (SELECT id FROM sight ORDER BY id DESC LIMIT 1 OFFSET ?)";
        self.conn.execute(sql, [most])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Area, Change, Filter};

    fn seen(id: i64, end_ms: Option<i64>) -> Change {
        Change::Event(Event {
            id,
            camera: "gate".into(),
            object: Object::Person,
            start_ms: id * 1000,
            last_ms: id * 1000 + 500,
            end_ms,
            score: 0.8,
            best_ms: id * 1000,
            area: Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: crate::Recognised::default(),
        })
    }

    #[test]
    fn events_are_described_after_their_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let sight = |event, scene, byte| Change::Sight(event, scene, vec![byte]);
        events
            .apply(&[
                seen(1, Some(1500)),
                seen(2, Some(2500)),
                seen(3, None),
                Change::Thumbnail(2, vec![9]),
                sight(1, false, 1),
                sight(2, false, 2),
                sight(2, true, 3),
                sight(2, false, 4),
                sight(3, false, 5),
            ])
            .unwrap();
        assert_eq!(events.undescribed_count().unwrap(), 3);
        let (event, sights) = events.undescribed().unwrap().unwrap();
        assert_eq!(event.id, 2, "the newest that has ended");
        assert_eq!(sights.best, Some(vec![9]));
        assert_eq!(sights.object, [[2], [4]]);
        assert_eq!(sights.scene, [[3]]);

        let shadow = Description {
            text: "A shadow of a tree.".into(),
            confirmed: false,
        };
        events.described(2, Some(&shadow), None).unwrap();
        assert_eq!(events.get(2).unwrap().unwrap().description, Some(shadow));
        // An event that is given up does not come again.
        assert_eq!(events.undescribed().unwrap().unwrap().0.id, 1);
        events.described(1, None, None).unwrap();
        assert_eq!(events.get(1).unwrap().unwrap().description, None);
        assert_eq!(events.undescribed().unwrap(), None);

        let mut filter = Filter {
            limit: 9,
            ..Filter::default()
        };
        assert_eq!(events.list(&filter).unwrap().len(), 3);
        filter.hide_doubtful = true;
        let ids: Vec<_> = events.list(&filter).unwrap().iter().map(|e| e.id).collect();
        assert_eq!(ids, [3, 1], "events without a description stay");

        assert_eq!(events.limit_sights(0).unwrap(), 1);
        events.forget_before(i64::MAX, 9).unwrap();
        let left = "SELECT count(*) FROM description";
        let left: u32 = events.conn.query_row(left, [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        // The event is gone by the time the model answers.
        let late = Description {
            text: "Late.".into(),
            confirmed: true,
        };
        events.described(1, Some(&late), Some(Object::Cat)).unwrap();
        assert_eq!(events.get(1).unwrap(), None);
    }

    #[test]
    fn a_corrected_kind_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let object = |events: &Events| events.get(1).unwrap().unwrap().object;
        let as_dog = |end_ms| match seen(1, end_ms) {
            Change::Event(e) => Change::Event(Event {
                object: Object::Dog,
                ..e
            }),
            other => other,
        };
        events.apply(&[seen(1, None)]).unwrap();
        // Until then the detection may change its mind.
        events.apply(&[as_dog(Some(2000))]).unwrap();
        assert_eq!(object(&events), Object::Dog);
        let said = Description {
            text: "A cat.".into(),
            confirmed: true,
        };
        events.described(1, Some(&said), Some(Object::Cat)).unwrap();
        // The cat comes back and its event goes on.
        events.apply(&[as_dog(None)]).unwrap();
        assert_eq!(object(&events), Object::Cat);
        assert_eq!(events.get(1).unwrap().unwrap().end_ms, None);
    }
}
