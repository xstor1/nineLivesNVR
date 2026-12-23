//! Number plates and faces of events.
//!
//! An event is looked at twice: soon after it has begun, because a car may stay for
//! days, and again after its end.

use config::Object;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use crate::{Event, Events, Result, event, read};

/// What was recognised in an event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Recognised {
    /// There is a picture of a face.
    pub face: bool,
    /// Number of the person in [`crate::People`], if the face is known.
    pub person: Option<i64>,
    /// Names are filled in by [`crate::People::name`].
    pub name: Option<String>,
    pub plate: Option<String>,
    pub plate_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FaceSeen {
    pub time_ms: i64,
    pub jpeg: Vec<u8>,
    pub vector: Vec<f32>,
    /// How good the picture is, to compare those of one event.
    pub quality: f32,
    pub person: Option<i64>,
    pub likeness: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlateSeen {
    pub time_ms: i64,
    pub jpeg: Vec<u8>,
    pub text: String,
    pub sure: f32,
}

/// What [`event`] reads after the description.
pub(crate) const COLUMNS: &str = "EXISTS (SELECT 1 FROM face WHERE face.event = event.id), \
     (SELECT person FROM face WHERE face.event = event.id), \
     (SELECT text FROM plate WHERE plate.event = event.id)";
pub(crate) const NOTHING: &str = "0, NULL, NULL";

pub(crate) fn recognised(row: &Row<'_>, first: usize) -> Result<Recognised> {
    Ok(Recognised {
        face: row.get(first)?,
        person: row.get(first + 1)?,
        plate: row.get(first + 2)?,
        ..Recognised::default()
    })
}

fn to_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn from_bytes(bytes: &[u8]) -> Vec<f32> {
    let numbers = bytes.as_chunks::<4>().0.iter();
    numbers.map(|b| f32::from_le_bytes(*b)).collect()
}

/// The number plate as it is compared: O and 0, I and 1 look the same.
pub(crate) const PLAIN: &str = "replace(replace(text, 'O', '0'), 'I', '1')";

impl Events {
    /// The next event to look at, the newest first, and whether it has ended. An event
    /// without a look must have begun after `since`, otherwise all the past would be
    /// looked at when somebody switches it on. Everything waits until `before`, so that
    /// there is something to see.
    pub fn unlooked(
        &self,
        objects: &[Object],
        since: i64,
        before: i64,
    ) -> Result<Option<(Event, bool)>> {
        let names: Vec<_> = objects.iter().map(|o| format!("'{}'", o.name())).collect();
        let names = names.join(",");
        let sql = format!(
            "SELECT {} FROM event WHERE id = (SELECT max(id) FROM ( \
               SELECT id FROM event WHERE start_ms > ?1 AND start_ms < ?2 \
                 AND object IN ({names}) \
                 AND NOT EXISTS (SELECT 1 FROM look WHERE look.event = event.id) \
               UNION ALL \
               SELECT e.id FROM look JOIN event e ON e.id = look.event \
                 WHERE NOT look.ended AND e.end_ms < ?2 AND e.object IN ({names})))",
            read(true, true)
        );
        let found = self
            .conn
            .prepare_cached(&sql)?
            .query_row([since, before], event)
            .optional()?;
        Ok(found.map(|e| {
            let ended = e.end_ms.is_some();
            (e, ended)
        }))
    }

    pub fn face(&self, event: i64) -> Result<Option<FaceSeen>> {
        let sql = "SELECT time_ms, jpeg, vector, quality, person, likeness FROM face \
                   WHERE event = ?";
        let read = |row: &Row<'_>| {
            let vector: Vec<u8> = row.get(2)?;
            Ok(FaceSeen {
                time_ms: row.get(0)?,
                jpeg: row.get(1)?,
                vector: from_bytes(&vector),
                quality: row.get(3)?,
                person: row.get(4)?,
                likeness: row.get(5)?,
            })
        };
        self.conn.query_row(sql, [event], read).optional()
    }

    pub fn plate(&self, event: i64) -> Result<Option<PlateSeen>> {
        let sql = "SELECT time_ms, jpeg, text, sure FROM plate WHERE event = ?";
        let read = |row: &Row<'_>| {
            Ok(PlateSeen {
                time_ms: row.get(0)?,
                jpeg: row.get(1)?,
                text: row.get(2)?,
                sure: row.get(3)?,
            })
        };
        self.conn.query_row(sql, [event], read).optional()
    }

    /// Notes that the event was looked at. What was not found leaves everything as it is.
    pub fn looked(
        &mut self,
        event: i64,
        ended: bool,
        face: Option<&FaceSeen>,
        plate: Option<&PlateSeen>,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        // It may have been deleted in the meantime.
        let there = "SELECT EXISTS (SELECT 1 FROM event WHERE id = ?)";
        if !tx.query_row(there, [event], |r| r.get(0))? {
            return Ok(());
        }
        let sql = "INSERT OR REPLACE INTO look (event, ended) VALUES (?, ?)";
        tx.execute(sql, params![event, ended])?;
        if let Some(f) = face {
            tx.execute(
                "INSERT OR REPLACE INTO face \
                 (event, time_ms, jpeg, vector, quality, person, likeness) \
                 VALUES (?,?,?,?,?,?,?)",
                params![
                    event,
                    f.time_ms,
                    f.jpeg,
                    to_bytes(&f.vector),
                    f.quality,
                    f.person,
                    f.likeness
                ],
            )?;
        }
        if let Some(p) = plate {
            tx.execute(
                "INSERT OR REPLACE INTO plate (event, time_ms, jpeg, text, sure) \
                 VALUES (?,?,?,?,?)",
                params![event, p.time_ms, p.jpeg, p.text, p.sure],
            )?;
        }
        tx.commit()
    }

    /// Decides again who all the faces belong to. Returns how many changed.
    pub fn who_is_who(&mut self, who: impl Fn(&[f32]) -> (Option<i64>, f32)) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut changed = Vec::new();
        {
            let mut statement = tx.prepare("SELECT event, vector, person FROM face")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let vector: Vec<u8> = row.get(1)?;
                let before: Option<i64> = row.get(2)?;
                let (person, likeness) = who(&from_bytes(&vector));
                if person != before {
                    changed.push((row.get::<_, i64>(0)?, person, likeness));
                }
            }
            let sql = "UPDATE face SET person = ?, likeness = ? WHERE event = ?";
            let mut update = tx.prepare(sql)?;
            for (event, person, likeness) in &changed {
                update.execute(params![person, likeness, event])?;
            }
        }
        tx.commit()?;
        Ok(changed.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Area, Change, Filter};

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
            description: None,
            recognised: Recognised::default(),
        })
    }

    fn face(vector: [f32; 2]) -> FaceSeen {
        FaceSeen {
            time_ms: 5,
            jpeg: vec![1],
            vector: vector.to_vec(),
            quality: 0.5,
            person: None,
            likeness: 0.1,
        }
    }

    fn plate(text: &str) -> PlateSeen {
        PlateSeen {
            time_ms: 6,
            jpeg: vec![2],
            text: text.into(),
            sure: 0.9,
        }
    }

    #[test]
    fn events_are_looked_at_soon_and_after_their_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let (person, car, cat) = (Object::Person, Object::Car, Object::Cat);
        events
            .apply(&[
                seen(1, car, Some(1500)),
                seen(2, car, None),
                seen(3, cat, None),
                seen(4, person, None),
            ])
            .unwrap();
        let next = |events: &Events, since, before| {
            let found = events.unlooked(&[person, car], since, before).unwrap();
            found.map(|(e, ended)| (e.id, ended))
        };
        // The person has only just appeared, and the first car is history.
        assert_eq!(next(&events, 1000, 4000), Some((2, false)));
        events
            .looked(2, false, None, Some(&plate("1AB2345")))
            .unwrap();
        assert_eq!(next(&events, 1000, 4000), None);
        assert_eq!(next(&events, 0, 4000), Some((1, true)));
        assert_eq!(next(&events, 1000, 4001), Some((4, false)));
        events
            .looked(4, false, Some(&face([1.0, 0.0])), None)
            .unwrap();
        // The car leaves days later.
        events.apply(&[seen(2, car, Some(90_000))]).unwrap();
        assert_eq!(next(&events, 80_000, 90_000), None);
        assert_eq!(next(&events, 80_000, 90_001), Some((2, true)));
        events.looked(2, true, None, None).unwrap();
        assert_eq!(next(&events, 80_000, 99_000), None);
        // What was found before stays, also when the event is stored again.
        let car = events.get(2).unwrap().unwrap().recognised;
        assert_eq!((car.face, car.plate.as_deref()), (false, Some("1AB2345")));
        assert_eq!(events.plate(2).unwrap(), Some(plate("1AB2345")));
        assert_eq!(events.face(4).unwrap(), Some(face([1.0, 0.0])));
        assert!(events.get(4).unwrap().unwrap().recognised.face);

        // An event that is gone does not come back.
        events
            .looked(9, true, Some(&face([1.0, 0.0])), None)
            .unwrap();
        assert_eq!(events.face(9).unwrap(), None);
        events.forget_before(i64::MAX, 9).unwrap();
        for table in ["look", "plate"] {
            let sql = format!("SELECT count(*) FROM {table} WHERE event = 2");
            let left: u32 = events.conn.query_row(&sql, [], |r| r.get(0)).unwrap();
            assert_eq!(left, 0, "{table}");
        }
    }

    #[test]
    fn events_are_found_by_people_and_plates() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let changes: Vec<_> = (1..=4).map(|i| seen(i, Object::Person, Some(9))).collect();
        events.apply(&changes).unwrap();
        events
            .looked(1, true, Some(&face([1.0, 0.0])), None)
            .unwrap();
        events
            .looked(2, true, Some(&face([0.0, 1.0])), None)
            .unwrap();
        events
            .looked(3, true, None, Some(&plate("5O1 23I")))
            .unwrap();
        // Somebody is given a name.
        let anna = |v: &[f32]| (v[0] > 0.5).then_some(7);
        assert_eq!(events.who_is_who(|v| (anna(v), v[0])).unwrap(), 1);
        assert_eq!(events.who_is_who(|v| (anna(v), v[0])).unwrap(), 0);
        let ids = |change: &dyn Fn(&mut Filter)| {
            let mut filter = Filter {
                limit: 9,
                ..Filter::default()
            };
            change(&mut filter);
            let list = events.list(&filter).unwrap();
            list.iter().map(|e| e.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(&|f| f.people = vec![7]), [1]);
        assert_eq!(ids(&|f| f.people = vec![8]), [0; 0]);
        assert_eq!(ids(&|f| f.strangers = true), [2]);
        assert_eq!(
            ids(&|f| {
                f.strangers = true;
                f.people = vec![7];
            }),
            [2, 1]
        );
        // The letters as they are compared.
        assert_eq!(ids(&|f| f.plate = Some("501".into())), [3]);
        assert_eq!(ids(&|f| f.plate = Some("%".into())), [0; 0]);
        assert_eq!(ids(&|f| f.plate = Some(String::new())), [3]);
    }
}
