//! How fast something drove, where somebody has measured the road.

use rusqlite::{Row, params};
use serde::Serialize;

use crate::Result;

/// The highest speed of an event and the zone in which it was.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speed {
    pub kmh: f64,
    pub zone: String,
}

/// What [`speed`] reads.
pub(crate) const COLUMNS: &str = "(SELECT kmh FROM speed WHERE speed.event = event.id), \
     (SELECT zone FROM speed WHERE speed.event = event.id)";
pub(crate) const NOTHING: &str = "NULL, NULL";

pub(crate) fn speed(row: &Row<'_>, first: usize) -> Result<Option<Speed>> {
    let kmh: Option<f64> = row.get(first)?;
    let zone: Option<String> = row.get(first + 1)?;
    Ok(kmh.zip(zone).map(|(kmh, zone)| Speed { kmh, zone }))
}

pub(crate) fn save(
    tx: &rusqlite::Transaction<'_>,
    event: i64,
    speed: Option<&Speed>,
) -> Result<()> {
    if let Some(speed) = speed {
        let sql = "INSERT OR REPLACE INTO speed (event, kmh, zone) VALUES (?, ?, ?)";
        tx.prepare_cached(sql)?
            .execute(params![event, speed.kmh, speed.zone])?;
        only_vehicles(tx, event)
    } else {
        let sql = "DELETE FROM speed WHERE event = ?";
        tx.prepare_cached(sql)?.execute([event])?;
        Ok(())
    }
}

/// It may have turned out to be something else, whose speed means nothing.
pub(crate) fn only_vehicles(tx: &rusqlite::Transaction<'_>, event: i64) -> Result<()> {
    let sql = "DELETE FROM speed WHERE event = ?1 AND NOT EXISTS (SELECT 1 FROM event WHERE \
               id = ?1 AND object IN ('car', 'truck', 'bus', 'bicycle', 'motorcycle'))";
    tx.prepare_cached(sql)?.execute([event])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use config::Object;

    use super::*;
    use crate::{Area, Change, Event, Events, Filter, Recognised};

    fn drove(id: i64, kmh: Option<f64>) -> Change {
        let zone = "Road".to_owned();
        Change::Event(Event {
            id,
            camera: "gate".into(),
            object: Object::Car,
            start_ms: id,
            last_ms: id,
            end_ms: Some(id),
            score: 0.8,
            best_ms: id,
            area: Area::default(),
            zones: vec![zone.clone()],
            speed: kmh.map(|kmh| Speed { kmh, zone }),
            description: None,
            recognised: Recognised::default(),
        })
    }

    #[test]
    fn only_vehicles_keep_a_speed() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        let speed = |db: &Events| {
            let events = db.list(&Filter {
                limit: 10,
                ..Filter::default()
            });
            events.unwrap()[0].speed.as_ref().map(|s| s.kmh)
        };
        db.apply(&[drove(1, Some(47.3))]).unwrap();
        assert_eq!(speed(&db), Some(47.3));
        // The analysis takes it for a person now.
        db.apply(&[drove(1, None)]).unwrap();
        assert_eq!(speed(&db), None);
        // The language model says that it was a dog, and the analysis does not know.
        db.apply(&[drove(1, Some(20.0))]).unwrap();
        db.described(1, None, Some(Object::Truck)).unwrap();
        assert_eq!(speed(&db), Some(20.0));
        db.described(1, None, Some(Object::Dog)).unwrap();
        assert_eq!(speed(&db), None);
    }

    #[test]
    fn events_are_found_by_their_speed() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        let changes = [drove(1, Some(31.5)), drove(2, None), drove(3, Some(52.0))];
        db.apply(&changes).unwrap();
        let found = |db: &Events, min_kmh| -> Vec<_> {
            let filter = Filter {
                min_kmh,
                limit: 10,
                ..Filter::default()
            };
            let events = db.list(&filter).unwrap().into_iter();
            events.map(|e| (e.id, e.speed.map(|s| s.kmh))).collect()
        };
        let all = [(3, Some(52.0)), (2, None), (1, Some(31.5))];
        assert_eq!(found(&db, None), all);
        assert_eq!(found(&db, Some(50.0)), [all[0]]);
        assert_eq!(found(&db, Some(10.0)), [all[0], all[2]]);
        db.forget_before(3, 10).unwrap();
        let left: i64 = (db.conn)
            .query_row("SELECT count(*) FROM speed", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 1);
        // The analysis may still be the one of an older version.
        db.conn.execute_batch("DROP TABLE speed").unwrap();
        assert_eq!(found(&db, None), [(3, None)]);
        assert_eq!(found(&db, Some(50.0)), []);
    }
}
