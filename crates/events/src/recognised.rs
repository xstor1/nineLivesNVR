//! Number plates and faces of events.
//!
//! An event is looked at twice: soon after it has begun, because a car may stay for
//! days, and again after its end. The second time only at other moments.

use config::Object;
use rusqlite::TransactionBehavior::Immediate;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

use crate::{Area, Event, Events, Result, area, event, read};

/// Events that go on longer than this do not hide others any more, unless they are
/// still open.
const LONG_MS: i64 = 86_400_000;

/// What was recognised in an event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Recognised {
    /// There is a picture of a face, or of a cat or a dog.
    pub face: bool,
    /// Number of the person in [`crate::People`], if the face is known.
    pub person: Option<i64>,
    /// Names are filled in by [`crate::People::name`].
    pub name: Option<String>,
    pub plate: Option<String>,
    pub plate_name: Option<String>,
}

/// Only such faces and animals are shown to somebody who gives names.
pub const CLEAR: f32 = 1.0;

/// The face of a person, or a cat or a dog as a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceSeen {
    pub time_ms: i64,
    pub jpeg: Vec<u8>,
    pub vector: Vec<f32>,
    /// How clear the face is. From [`CLEAR`] on people can tell who it is.
    pub quality: f32,
    pub person: Option<i64>,
    pub likeness: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlateSeen {
    pub time_ms: i64,
    pub jpeg: Vec<u8>,
    pub text: String,
    /// Of the best reading.
    pub sure: f32,
    /// The sum of all readings that agree.
    pub votes: f32,
}

/// One look at an event.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    /// The event had ended.
    pub ended: bool,
    /// All moments that have been looked at, also before.
    pub moments: Vec<i64>,
    /// `None` leaves what was known.
    pub face: Option<FaceSeen>,
    pub plate: Option<PlateSeen>,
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

fn names(objects: &[Object]) -> String {
    let names: Vec<_> = objects.iter().map(|o| format!("'{}'", o.name())).collect();
    names.join(",")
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
        let names = names(objects);
        let sql = format!(
            "SELECT {} FROM event WHERE id = (SELECT max(id) FROM ( \
               SELECT id FROM event WHERE start_ms > ?1 AND start_ms < ?2 \
                 AND object IN ({names}) \
                 AND NOT EXISTS (SELECT 1 FROM look WHERE look.event = event.id) \
               UNION ALL \
               SELECT e.id FROM look JOIN event e ON e.id = look.event \
                 WHERE NOT look.ended AND e.end_ms < ?2 AND e.object IN ({names})))",
            read(true, true, true)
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

    /// How many events in this time nobody has looked at yet.
    pub fn unlooked_count(&self, objects: &[Object], after: i64, until: i64) -> Result<u32> {
        let sql = format!(
            "SELECT count(*) FROM event WHERE start_ms > ? AND start_ms <= ? \
             AND object IN ({}) \
             AND NOT EXISTS (SELECT 1 FROM look WHERE look.event = event.id)",
            names(objects)
        );
        self.conn
            .prepare_cached(&sql)?
            .query_row([after, until], |r| r.get(0))
    }

    /// Moments of the event that were looked at.
    pub fn looked_at(&self, event: i64) -> Result<Vec<i64>> {
        let sql = "SELECT moments FROM look WHERE event = ?";
        let text: Option<String> = self.conn.query_row(sql, [event], |r| r.get(0)).optional()?;
        Ok(text.map_or_else(Vec::new, |t| serde_json::from_str(&t).unwrap_or_default()))
    }

    /// Where other objects of these kinds were on the same picture: the places
    /// before and after this moment.
    pub fn others(&self, event: &Event, objects: &[Object], ms: i64) -> Result<Vec<Area>> {
        let sql = format!(
            "WITH seen AS (SELECT id FROM event \
               WHERE camera = ?1 AND id != ?2 AND object IN ({}) AND start_ms <= ?3 \
               AND start_ms > ?4 AND last_ms >= ?3 \
             UNION SELECT id FROM event \
               WHERE end_ms IS NULL AND camera = ?1 AND id != ?2 AND object IN ({}) \
               AND start_ms <= ?3) \
             SELECT x, y, w, h FROM seen JOIN point ON point.event = seen.id \
               AND time_ms IN ( \
                 (SELECT max(time_ms) FROM point WHERE event = seen.id AND time_ms <= ?3), \
                 (SELECT min(time_ms) FROM point WHERE event = seen.id AND time_ms > ?3))",
            names(objects),
            names(objects)
        );
        self.conn
            .prepare_cached(&sql)?
            .query_map(params![event.camera, event.id, ms, ms - LONG_MS], |r| {
                area(r, 0)
            })?
            .collect()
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

    /// Forgets the face of an event. `false` if there is none.
    pub fn forget_face(&self, event: i64, start_ms: i64) -> Result<bool> {
        let sql = "DELETE FROM face WHERE event = \
                   (SELECT id FROM event WHERE id = ? AND start_ms = ?)";
        Ok(self.conn.execute(sql, [event, start_ms])? > 0)
    }

    /// The numbers of exactly this picture, if it is the face of an event.
    pub fn numbers_of(&self, jpeg: &[u8]) -> Result<Option<Vec<f32>>> {
        // The length is known without reading all pictures.
        let sql = "SELECT vector FROM face WHERE length(jpeg) = ? AND jpeg = ? LIMIT 1";
        let size = i64::try_from(jpeg.len()).unwrap_or(i64::MAX);
        let read = |r: &Row<'_>| r.get::<_, Vec<u8>>(0);
        let found = self.conn.query_row(sql, params![size, jpeg], read);
        Ok(found.optional()?.map(|v| from_bytes(&v)))
    }

    /// Events with a face from before its quality was measured in the present way.
    pub fn unmeasured(&self) -> Result<Vec<i64>> {
        self.conn
            .prepare("SELECT event FROM face WHERE quality < 0 ORDER BY event")?
            .query_map([], |r| r.get(0))?
            .collect()
    }

    pub fn measured(&self, event: i64, quality: f32) -> Result<()> {
        let sql = "UPDATE face SET quality = ? WHERE event = ? AND quality < 0";
        self.conn.execute(sql, params![quality, event])?;
        Ok(())
    }

    pub fn plate(&self, event: i64) -> Result<Option<PlateSeen>> {
        let sql = "SELECT time_ms, jpeg, text, sure, votes FROM plate WHERE event = ?";
        let read = |row: &Row<'_>| {
            Ok(PlateSeen {
                time_ms: row.get(0)?,
                jpeg: row.get(1)?,
                text: row.get(2)?,
                sure: row.get(3)?,
                votes: row.get(4)?,
            })
        };
        self.conn.query_row(sql, [event], read).optional()
    }

    /// Notes that the event was looked at, and as what. What was not found leaves
    /// everything as it is.
    pub fn looked(&mut self, event: i64, was: Option<Object>, look: &Look) -> Result<()> {
        // It reads first. Without this another writer in between would make it fail.
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        // It may have been deleted in the meantime.
        let sql = "SELECT object IN ('cat', 'dog') FROM event WHERE id = ?";
        let pet = tx.query_row(sql, [event], |r| r.get(0)).optional()?;
        let Some(pet): Option<bool> = pet else {
            return Ok(());
        };
        // Or it has turned out to be a cat, and is looked at again as one.
        if was.is_some_and(|o| Object::PETS.contains(&o) != pet) {
            return Ok(());
        }
        let moments = serde_json::to_string(&look.moments).unwrap_or_else(|_| "[]".into());
        let sql = "INSERT OR REPLACE INTO look (event, ended, moments) VALUES (?, ?, ?)";
        tx.execute(sql, params![event, look.ended, moments])?;
        if let Some(f) = &look.face {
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
        if let Some(p) = &look.plate {
            tx.execute(
                "INSERT OR REPLACE INTO plate (event, time_ms, jpeg, text, sure, votes) \
                 VALUES (?,?,?,?,?,?)",
                params![event, p.time_ms, p.jpeg, p.text, p.sure, p.votes],
            )?;
        }
        tx.commit()
    }

    /// Decides again who all the faces belong to, either those of cats and dogs or all
    /// others, from their numbers and their quality. Returns how many changed.
    pub fn who_is_who(
        &mut self,
        pets: bool,
        who: impl Fn(&[f32], f32) -> (Option<i64>, f32),
    ) -> Result<usize> {
        // Comparing takes a while, so nobody has to wait for it.
        let mut changed = Vec::new();
        {
            // A person that turned out to be a car keeps the face.
            let mut statement = self.conn.prepare(
                "SELECT event, vector, person, quality FROM face \
                 JOIN event ON event.id = event WHERE (object IN ('cat', 'dog')) = ?",
            )?;
            let mut rows = statement.query([pets])?;
            while let Some(row) = rows.next()? {
                let vector: Vec<u8> = row.get(1)?;
                let before: Option<i64> = row.get(2)?;
                let (person, likeness) = who(&from_bytes(&vector), row.get(3)?);
                if person != before {
                    changed.push((row.get::<_, i64>(0)?, person, likeness));
                }
            }
        }
        if changed.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        {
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
            speed: None,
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
            votes: 1.7,
        }
    }

    fn look(ended: bool, face: Option<FaceSeen>, plate: Option<PlateSeen>) -> Look {
        Look {
            ended,
            moments: vec![],
            face,
            plate,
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
            .looked(2, None, &look(false, None, Some(plate("1AB2345"))))
            .unwrap();
        assert_eq!(next(&events, 1000, 4000), None);
        assert_eq!(next(&events, 0, 4000), Some((1, true)));
        assert_eq!(next(&events, 1000, 4001), Some((4, false)));
        events
            .looked(4, None, &look(false, Some(face([1.0, 0.0])), None))
            .unwrap();
        // The car leaves days later.
        events.apply(&[seen(2, car, Some(90_000))]).unwrap();
        assert_eq!(next(&events, 80_000, 90_000), None);
        assert_eq!(next(&events, 80_000, 90_001), Some((2, true)));
        events.looked(2, None, &look(true, None, None)).unwrap();
        assert_eq!(next(&events, 80_000, 99_000), None);
        // What was found before stays, also when the event is stored again.
        let car = events.get(2).unwrap().unwrap().recognised;
        assert_eq!((car.face, car.plate.as_deref()), (false, Some("1AB2345")));
        assert_eq!(events.plate(2).unwrap(), Some(plate("1AB2345")));
        assert_eq!(events.face(4).unwrap(), Some(face([1.0, 0.0])));
        assert!(events.get(4).unwrap().unwrap().recognised.face);

        // Only of exactly this event.
        assert!(!events.forget_face(4, 1).unwrap());
        assert!(events.forget_face(4, 4000).unwrap() && !events.forget_face(4, 4000).unwrap());
        assert_eq!(events.face(4).unwrap(), None);

        // An event that is gone does not come back.
        events
            .looked(9, None, &look(true, Some(face([1.0, 0.0])), None))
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
    fn an_event_that_goes_on_is_looked_at_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let person = [Object::Person];
        let next = |events: &Events| events.unlooked(&person, 0, 99_000).unwrap();
        events.apply(&[seen(1, person[0], Some(1500))]).unwrap();
        assert_eq!(events.unlooked_count(&person, 0, 1000).unwrap(), 1);
        assert_eq!(events.unlooked_count(&person, 1000, 9000).unwrap(), 0);
        let first = Look {
            moments: vec![1000, 1500],
            ..look(true, Some(face([1.0, 0.0])), None)
        };
        events.looked(1, None, &first).unwrap();
        assert_eq!(events.unlooked_count(&person, 0, 1000).unwrap(), 0);
        assert_eq!(events.looked_at(1).unwrap(), [1000, 1500]);
        assert_eq!(events.looked_at(2).unwrap(), [0; 0]);
        assert!(next(&events).is_none());
        // The same person comes back.
        events.apply(&[seen(1, person[0], None)]).unwrap();
        assert!(next(&events).is_none());
        events.apply(&[seen(1, person[0], Some(9000))]).unwrap();
        assert!(next(&events).unwrap().1);
        assert_eq!(events.looked_at(1).unwrap(), [1000, 1500]);
    }

    #[test]
    fn a_name_can_be_given_while_events_are_stored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        let mut events = Events::open(&path).unwrap();
        let mut store = Events::open(&path).unwrap();
        events.apply(&[seen(1, Object::Person, None)]).unwrap();
        let found = look(false, Some(face([1.0, 0.0])), None);
        events.looked(1, None, &found).unwrap();
        // The store writes while the faces are being compared.
        let store = std::cell::RefCell::new(&mut store);
        let who = |_: &[f32], _: f32| {
            let event = seen(2, Object::Person, None);
            store.borrow_mut().apply(&[event]).unwrap();
            (Some(7), 0.9)
        };
        assert_eq!(events.who_is_who(false, who).unwrap(), 1);
        assert_eq!(events.face(1).unwrap().unwrap().person, Some(7));
    }

    #[test]
    fn others_on_the_same_picture_are_known() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let point = |event, time_ms, x| {
            let area = Area {
                x,
                ..Area::default()
            };
            let score = 0.9;
            Change::Point(
                event,
                crate::Point {
                    time_ms,
                    area,
                    score,
                },
            )
        };
        let car = Object::Car;
        let mut changes = vec![
            seen(1, car, None),
            seen(2, car, None),
            seen(3, car, Some(3500)),
            seen(4, Object::Person, None),
        ];
        for (id, time, x) in [
            (1, 2000, 0.1),
            (2, 2000, 0.2),
            (2, 3000, 0.3),
            (2, 4000, 0.4),
            (3, 3000, 0.5),
            (4, 3000, 0.6),
        ] {
            changes.push(point(id, time, x));
        }
        events.apply(&changes).unwrap();
        let first = events.get(1).unwrap().unwrap();
        let places = |ms| {
            let others = events.others(&first, &[car], ms).unwrap();
            let mut places: Vec<_> = others.iter().map(|a| (a.x * 10.0).round()).collect();
            places.sort_by(f32::total_cmp);
            places
        };
        assert_eq!(places(1500), [0.0; 0]);
        // One that is still there stays where it was seen last.
        assert_eq!(places(9000), [4.0]);
        assert_eq!(places(3200), [3.0, 4.0, 5.0]);
    }

    #[test]
    fn a_cat_that_was_taken_for_a_person_is_looked_at_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let seen_well = |numbers| Look {
            moments: vec![5],
            ..look(true, Some(face(numbers)), None)
        };
        let changes = [1, 2].map(|i| seen(i, Object::Person, Some(9)));
        events.apply(&changes).unwrap();
        for id in [1, 2] {
            events.looked(id, None, &seen_well([1.0, 0.0])).unwrap();
        }
        let left = |events: &Events, id| {
            let looks = !events.looked_at(id).unwrap().is_empty();
            (events.face(id).unwrap().is_some(), looks)
        };
        assert_eq!(left(&events, 1), (true, true));
        // Nothing changes, and then the kind does.
        events.apply(&[seen(2, Object::Person, Some(9))]).unwrap();
        events.apply(&[seen(1, Object::Cat, Some(9))]).unwrap();
        assert_eq!(left(&events, 1), (false, false));
        assert_eq!(left(&events, 2), (true, true));
        // Of a cat and a dog the same is looked at.
        events.looked(1, None, &seen_well([0.0, 1.0])).unwrap();
        events.apply(&[seen(1, Object::Dog, Some(9))]).unwrap();
        assert_eq!(left(&events, 1), (true, true));
        // Faces of people and animals are never compared.
        let tom = |_: &[f32], _| (Some(7), 0.9);
        assert_eq!(events.who_is_who(true, tom).unwrap(), 1);
        assert_eq!(events.face(2).unwrap().unwrap().person, None);
        // Whatever is no animal belongs to people.
        events.apply(&[seen(2, Object::Car, Some(9))]).unwrap();
        assert_eq!(events.who_is_who(false, tom).unwrap(), 1);
        assert_eq!(events.face(2).unwrap().unwrap().person, Some(7));

        // It is corrected while somebody looks for a face.
        events.apply(&[seen(3, Object::Person, Some(9))]).unwrap();
        events.apply(&[seen(3, Object::Cat, Some(9))]).unwrap();
        let late = seen_well([1.0, 0.0]);
        events.looked(3, Some(Object::Person), &late).unwrap();
        assert_eq!(left(&events, 3), (false, false));
        events.looked(3, Some(Object::Dog), &late).unwrap();
        assert_eq!(left(&events, 3), (true, true));
    }

    #[test]
    fn faces_that_an_older_version_found_on_cats_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.db");
        let mut events = Events::open(&path).unwrap();
        let changes = [(1, Object::Cat), (2, Object::Person), (3, Object::Car)];
        let changes = changes.map(|(id, object)| seen(id, object, Some(9)));
        events.apply(&changes).unwrap();
        for id in 1..=3 {
            let found = look(true, Some(face([1.0, 0.0])), Some(plate("1AB2345")));
            events.looked(id, None, &found).unwrap();
        }
        let sql = "SELECT user_version FROM pragma_user_version";
        let version: i64 = events.conn.query_row(sql, [], |r| r.get(0)).unwrap();
        let older = version - 1;
        let back = format!("DROP TRIGGER other_look; PRAGMA user_version = {older};");
        events.conn.execute_batch(&back).unwrap();
        drop(events);
        let events = Events::open(&path).unwrap();
        let left = [1, 2, 3].map(|id| events.face(id).unwrap().is_some());
        assert_eq!(left, [false, true, true]);
        let sql = "SELECT count(*) FROM plate";
        let plates: i64 = events.conn.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(plates, 3);
    }

    #[test]
    fn events_are_found_by_people_and_plates() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let changes: Vec<_> = (1..=4).map(|i| seen(i, Object::Person, Some(9))).collect();
        events.apply(&changes).unwrap();
        events
            .looked(1, None, &look(true, Some(face([1.0, 0.0])), None))
            .unwrap();
        events
            .looked(2, None, &look(true, Some(face([0.0, 1.0])), None))
            .unwrap();
        events
            .looked(3, None, &look(true, None, Some(plate("5O1 23I"))))
            .unwrap();
        // Somebody is given a name.
        let anna = |v: &[f32]| (v[0] > 0.5).then_some(7);
        assert_eq!(events.who_is_who(false, |v, _| (anna(v), v[0])).unwrap(), 1);
        assert_eq!(events.who_is_who(false, |v, _| (anna(v), v[0])).unwrap(), 0);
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
        // This face is blurred, so nobody is asked who it is.
        let clear = |f: &mut Filter| (f.strangers, f.clear) = (true, true);
        assert_eq!(ids(&clear), [0; 0]);
        let sharp = FaceSeen {
            quality: CLEAR,
            ..face([0.0, 1.0])
        };
        let mut store = Events::open(&dir.path().join("events.db")).unwrap();
        store
            .looked(2, None, &look(true, Some(sharp), None))
            .unwrap();
        assert_eq!(ids(&clear), [2]);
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

    #[test]
    fn faces_from_before_are_measured_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let changes = [1, 2].map(|i| seen(i, Object::Person, Some(9)));
        events.apply(&changes).unwrap();
        let old = FaceSeen {
            quality: -1.0,
            jpeg: vec![7, 7],
            ..face([0.0, 1.0])
        };
        events
            .looked(1, None, &look(true, Some(old), None))
            .unwrap();
        events
            .looked(2, None, &look(true, Some(face([1.0, 0.0])), None))
            .unwrap();
        assert_eq!(events.unmeasured().unwrap(), [1]);
        events.measured(1, 1.5).unwrap();
        // A better picture has come in the meantime.
        events.measured(2, 9.0).unwrap();
        assert!(events.unmeasured().unwrap().is_empty());
        let quality = |id| events.face(id).unwrap().unwrap().quality;
        assert_eq!((quality(1), quality(2)), (1.5, 0.5));
        assert_eq!(events.numbers_of(&[7, 7]).unwrap(), Some(vec![0.0, 1.0]));
        assert_eq!(events.numbers_of(&[7, 8]).unwrap(), None);
    }
}
