//! What is in front of the cameras now, and in which zones.

use config::Object;
use rusqlite::params;

use crate::{Events, Result, overview::object};

/// Something that is seen at the moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct There {
    pub camera: String,
    pub object: Object,
    /// Where it stands now, not where it has been.
    pub zones: Vec<String>,
}

pub(crate) fn save(tx: &rusqlite::Transaction<'_>, event: i64, zones: &[String]) -> Result<()> {
    if zones.is_empty() {
        return forget(tx, event);
    }
    let zones = serde_json::to_string(zones).unwrap_or_else(|_| "[]".into());
    let sql = "INSERT OR REPLACE INTO inside (event, zones) VALUES (?, ?)";
    tx.prepare_cached(sql)?.execute(params![event, zones])?;
    Ok(())
}

pub(crate) fn forget(tx: &rusqlite::Transaction<'_>, event: i64) -> Result<()> {
    let sql = "DELETE FROM inside WHERE event = ?";
    tx.prepare_cached(sql)?.execute([event])?;
    Ok(())
}

impl Events {
    /// Everything that is seen at the moment. If the analysis has died, it is what was
    /// there then.
    pub fn there(&self) -> Result<Vec<There>> {
        // The table is made by the analysis, which may still be the one of an older version.
        let zones = if self.has("inside")? {
            "(SELECT i.zones FROM inside i WHERE i.event = event.id)"
        } else {
            "NULL"
        };
        let sql = format!("SELECT camera, object, {zones} FROM event WHERE end_ms IS NULL");
        let mut statement = self.conn.prepare_cached(&sql)?;
        let mut rows = statement.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let zones: Option<String> = row.get(2)?;
            let zones = zones.and_then(|text| serde_json::from_str(&text).ok());
            found.push(There {
                camera: row.get(0)?,
                object: object(row.get_ref(1)?.as_str()?)?,
                zones: zones.unwrap_or_default(),
            });
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Area, Change, Event, Recognised};

    fn open(id: i64, end_ms: Option<i64>) -> Change {
        Change::Event(Event {
            id,
            camera: "gate".into(),
            object: Object::Person,
            start_ms: id,
            last_ms: id,
            end_ms,
            score: 0.8,
            best_ms: id,
            area: Area::default(),
            zones: vec!["Street".into(), "Yard".into()],
            speed: None,
            description: None,
            recognised: Recognised::default(),
        })
    }

    #[test]
    fn only_who_is_still_in_a_zone_counts() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        let zones =
            |db: &Events| -> Vec<_> { db.there().unwrap().into_iter().map(|t| t.zones).collect() };
        db.apply(&[open(1, None), open(2, None)]).unwrap();
        // It has been in both, which does not say where it is.
        assert_eq!(zones(&db), [vec![""; 0], vec![]]);
        let inside = |zones: &[&str]| Change::Inside(1, zones.iter().map(|&z| z.into()).collect());
        db.apply(&[inside(&["Yard"])]).unwrap();
        assert_eq!(zones(&db), [vec!["Yard"], vec![]]);
        // Another state of the event does not change it.
        db.apply(&[open(1, None)]).unwrap();
        assert_eq!(zones(&db), [vec!["Yard"], vec![]]);
        db.apply(&[inside(&[])]).unwrap();
        assert_eq!(zones(&db), [vec![""; 0], vec![]]);

        db.apply(&[inside(&["Yard"]), open(1, Some(9))]).unwrap();
        assert_eq!(zones(&db), [vec![""; 0]]);
        // If it is back, it is not known yet where.
        db.apply(&[open(1, None)]).unwrap();
        assert_eq!(zones(&db), [vec![""; 0], vec![]]);
        db.apply(&[inside(&["Yard"])]).unwrap();
        db.end_unfinished().unwrap();
        db.apply(&[open(1, None)]).unwrap();
        assert_eq!(zones(&db), [vec![""; 0]]);
    }

    #[test]
    fn a_database_of_the_version_before_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        db.apply(&[open(1, None)]).unwrap();
        db.conn.execute_batch("DROP TABLE inside").unwrap();
        let there = db.there().unwrap();
        assert_eq!((there.len(), there[0].zones.len()), (1, 0));
    }
}
