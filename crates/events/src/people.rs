//! Names that people have given to faces and number plates, `known.db`.
//!
//! Only the web server writes to it. The analysis turns the pictures into numbers
//! itself, so another model later needs no new pictures.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::{Event, Result};

/// Pictures of one person. More make it slower, not better.
pub const MOST_PICTURES: u32 = 30;

/// Deleted faces that are remembered. Events older than so many are long gone.
const MOST_REFUSED: u32 = 20_000;

const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE person (
        id   INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE
    );
    CREATE TABLE picture (
        id     INTEGER PRIMARY KEY AUTOINCREMENT,
        person INTEGER NOT NULL,
        jpeg   BLOB    NOT NULL
    );
    CREATE INDEX picture_by_person ON picture (person);
    CREATE TABLE plate (
        plain TEXT PRIMARY KEY,
        text  TEXT NOT NULL,
        name  TEXT NOT NULL
    ) WITHOUT ROWID;
",
    "
    -- Once the same face could be given a name again and again.
    DELETE FROM picture WHERE id NOT IN (SELECT max(id) FROM picture GROUP BY jpeg);
",
    "
    -- Faces that somebody deleted, by their event. The time tells it from an event of a
    -- new database, which counts from 1 again.
    CREATE TABLE refused (
        event    INTEGER NOT NULL,
        start_ms INTEGER NOT NULL,
        PRIMARY KEY (event, start_ms)
    ) WITHOUT ROWID;
",
    "
    -- A cat or a dog.
    ALTER TABLE person ADD COLUMN pet INTEGER NOT NULL DEFAULT 0;
",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub id: i64,
    pub name: String,
    /// Not a person, but a cat or a dog.
    pub pet: bool,
    /// Numbers of the pictures.
    pub pictures: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnownPlate {
    pub text: String,
    pub name: String,
    /// As it is compared.
    #[serde(skip)]
    pub plain: String,
}

/// For comparing plates: O and 0, I and 1 look the same on many of them.
pub fn plain_plate(text: &str) -> String {
    let letters = text.chars().filter(char::is_ascii_alphanumeric);
    letters
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' => '1',
            c => c,
        })
        .collect()
}

/// Whether both are the same plate. One letter may be read wrongly, but only if
/// there are enough others.
pub fn same_plate(a: &str, b: &str) -> bool {
    let wrong = a.chars().zip(b.chars()).filter(|(a, b)| a != b).count();
    a == b || a.len() == b.len() && a.len() >= 6 && wrong == 1
}

pub struct People {
    conn: Connection,
}

impl People {
    pub fn open(path: &Path) -> Result<Self> {
        index::open(path, MIGRATIONS).map(|conn| Self { conn })
    }
    pub fn open_read_only(path: &Path) -> Result<Self> {
        index::open_read_only(path).map(|conn| Self { conn })
    }

    /// Another number means that somebody else has changed something.
    pub fn version(&self) -> Result<i64> {
        self.conn
            .pragma_query_value(None, "data_version", |r| r.get(0))
    }

    /// What to read for the kind. A file from before knows only people until something is
    /// written to it.
    fn pet(&self) -> Result<&'static str> {
        let there = "SELECT EXISTS (SELECT 1 FROM pragma_table_info('person') \
                     WHERE name = 'pet')";
        let there = self.conn.query_row(there, [], |r| r.get(0))?;
        Ok(if there { "pet" } else { "0" })
    }

    pub fn list(&self) -> Result<Vec<Person>> {
        let pet = self.pet()?;
        let sql = format!("SELECT id, name, {pet} FROM person ORDER BY name COLLATE NOCASE");
        let mut statement = self.conn.prepare_cached(&sql)?;
        let people = statement.query_map([], |r| {
            Ok(Person {
                id: r.get(0)?,
                name: r.get(1)?,
                pet: r.get(2)?,
                pictures: Vec::new(),
            })
        })?;
        let mut people: Vec<_> = people.collect::<Result<_>>()?;
        let sql = "SELECT id FROM picture WHERE person = ? ORDER BY id";
        let mut statement = self.conn.prepare_cached(sql)?;
        for person in &mut people {
            let ids = statement.query_map([person.id], |r| r.get(0))?;
            person.pictures = ids.collect::<Result<_>>()?;
        }
        Ok(people)
    }

    /// Gives back the person or the animal with this name, a new one if there is none. `None`
    /// if a person has the name that an animal should get, or the other way round.
    pub fn add(&mut self, name: &str, pet: bool) -> Result<Option<i64>> {
        let tx = self.conn.transaction()?;
        let sql = "INSERT OR IGNORE INTO person (name, pet) VALUES (?, ?)";
        tx.execute(sql, params![name, pet])?;
        let sql = "SELECT id FROM person WHERE name = ? AND pet = ?";
        let id = tx.query_row(sql, params![name, pet], |r| r.get(0));
        let id = id.optional()?;
        tx.commit()?;
        Ok(id)
    }

    /// `false` if there is no such person. Fails if the name is taken.
    pub fn rename(&self, id: i64, name: &str) -> Result<bool> {
        let sql = "UPDATE person SET name = ? WHERE id = ?";
        Ok(self.conn.execute(sql, params![name, id])? > 0)
    }

    /// Forgets the person with all pictures.
    pub fn remove(&mut self, id: i64) -> Result<bool> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM picture WHERE person = ?", [id])?;
        let gone = tx.execute("DELETE FROM person WHERE id = ?", [id])? > 0;
        tx.commit()?;
        Ok(gone)
    }

    /// `None` if there is no such person. Of too many pictures the oldest goes. The
    /// same picture belongs to one person only, whoever it was given to last.
    pub fn add_picture(&mut self, person: i64, jpeg: &[u8]) -> Result<Option<i64>> {
        let tx = self.conn.transaction()?;
        let sql = "INSERT INTO picture (person, jpeg) \
                   SELECT id, ?2 FROM person WHERE id = ?1";
        let added = tx.execute(sql, params![person, jpeg])? > 0;
        let id = tx.last_insert_rowid();
        if added {
            let sql = "DELETE FROM picture WHERE jpeg = ? AND id != ?";
            tx.execute(sql, params![jpeg, id])?;
        }
        let sql = "DELETE FROM picture WHERE person = ?1 AND id <= (SELECT id FROM picture \
                   WHERE person = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)";
        tx.execute(sql, params![person, MOST_PICTURES])?;
        tx.commit()?;
        Ok(added.then_some(id))
    }

    pub fn remove_picture(&self, id: i64) -> Result<bool> {
        let sql = "DELETE FROM picture WHERE id = ?";
        Ok(self.conn.execute(sql, [id])? > 0)
    }

    pub fn picture(&self, id: i64) -> Result<Option<Vec<u8>>> {
        let sql = "SELECT jpeg FROM picture WHERE id = ?";
        self.conn.query_row(sql, [id], |r| r.get(0)).optional()
    }

    /// Number, person and file of all pictures of people, or of animals.
    pub fn pictures(&self, pets: bool) -> Result<Vec<(i64, i64, Vec<u8>)>> {
        let pet = self.pet()?;
        let sql = format!(
            "SELECT picture.id, person, jpeg FROM picture JOIN person ON person.id = person \
             WHERE {pet} = {} ORDER BY picture.id",
            u8::from(pets)
        );
        self.conn
            .prepare_cached(&sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
    }

    /// The face of this event is worth nothing: blurred, or on a television. It is not
    /// looked for again.
    pub fn refuse(&mut self, event: i64, start_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let sql = "INSERT OR IGNORE INTO refused (event, start_ms) VALUES (?, ?)";
        tx.execute(sql, [event, start_ms])?;
        let sql = "DELETE FROM refused WHERE start_ms < (SELECT start_ms FROM refused \
                   ORDER BY start_ms DESC LIMIT 1 OFFSET ?)";
        tx.execute(sql, [MOST_REFUSED - 1])?;
        tx.commit()
    }

    /// Number and beginning of the events whose face was deleted.
    pub fn refused(&self) -> Result<HashSet<(i64, i64)>> {
        // A file from before has no such table until something is written to it.
        let there = "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'refused')";
        if !self.conn.query_row(there, [], |r| r.get(0))? {
            return Ok(HashSet::new());
        }
        self.conn
            .prepare_cached("SELECT event, start_ms FROM refused")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    pub fn plates(&self) -> Result<Vec<KnownPlate>> {
        self.conn
            .prepare_cached(
                "SELECT plain, text, name FROM plate ORDER BY name COLLATE NOCASE, plain",
            )?
            .query_map([], |r| {
                Ok(KnownPlate {
                    plain: r.get(0)?,
                    text: r.get(1)?,
                    name: r.get(2)?,
                })
            })?
            .collect()
    }

    pub fn name_plate(&self, text: &str, name: &str) -> Result<()> {
        let sql = "INSERT OR REPLACE INTO plate (plain, text, name) VALUES (?, ?, ?)";
        self.conn
            .execute(sql, params![plain_plate(text), text, name])?;
        Ok(())
    }

    pub fn forget_plate(&self, text: &str) -> Result<bool> {
        let sql = "DELETE FROM plate WHERE plain = ?";
        Ok(self.conn.execute(sql, [plain_plate(text)])? > 0)
    }

    /// Fills in the names of everybody and everything known, and leaves out faces that
    /// were deleted.
    pub fn name(&self, events: &mut [Event]) -> Result<()> {
        if events.iter().any(|e| e.recognised.face) {
            let refused = self.refused()?;
            let gone = |e: &&mut Event| refused.contains(&(e.id, e.start_ms));
            for event in events.iter_mut().filter(gone) {
                (event.recognised.face, event.recognised.person) = (false, None);
            }
        }
        if events
            .iter()
            .all(|e| e.recognised.person.is_none() && e.recognised.plate.is_none())
        {
            return Ok(());
        }
        let mut statement = self.conn.prepare_cached("SELECT id, name FROM person")?;
        let names = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let names: BTreeMap<i64, String> = names.collect::<Result<_>>()?;
        let plates = self.plates()?;
        for r in events.iter_mut().map(|e| &mut e.recognised) {
            r.name = r.person.and_then(|p| names.get(&p).cloned());
            if let Some(text) = &r.plate {
                let text = plain_plate(text);
                // The right one first, then one that differs a little. If there are
                // two of those, such as cars of one company, nobody knows which.
                let known = plates.iter().find(|p| p.plain == text).or_else(|| {
                    let mut near = plates.iter().filter(|p| same_plate(&p.plain, &text));
                    near.next().filter(|_| near.next().is_none())
                });
                r.plate_name = known.map(|p| p.name.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use config::Object;

    use super::*;
    use crate::{Area, Recognised};

    fn event(person: Option<i64>, plate: Option<&str>) -> Event {
        Event {
            id: 1,
            camera: "gate".into(),
            object: Object::Person,
            start_ms: 0,
            last_ms: 0,
            end_ms: None,
            score: 0.5,
            best_ms: 0,
            area: Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: Recognised {
                face: person.is_some(),
                person,
                plate: plate.map(Into::into),
                ..Recognised::default()
            },
        }
    }

    #[test]
    fn animals_are_kept_apart_from_people() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.db");
        // A file of an earlier version, which the analysis reads before anything is written.
        let before = index::open(&path, &MIGRATIONS[..3]).unwrap();
        before
            .execute("INSERT INTO person (name) VALUES ('Anna')", [])
            .unwrap();
        before
            .execute("INSERT INTO picture (person, jpeg) VALUES (1, x'01')", [])
            .unwrap();
        drop(before);
        let reader = People::open_read_only(&path).unwrap();
        assert!(!reader.list().unwrap()[0].pet);
        assert_eq!(reader.pictures(false).unwrap().len(), 1);
        assert!(reader.pictures(true).unwrap().is_empty());

        let mut people = People::open(&path).unwrap();
        let tom = people.add("Tom", true).unwrap().unwrap();
        assert_eq!(people.add("tom", true).unwrap(), Some(tom));
        // One name would stand for two.
        assert_eq!(people.add("Tom", false).unwrap(), None);
        assert_eq!(people.add("Anna", true).unwrap(), None);
        people.add_picture(tom, &[2]).unwrap();
        let list = reader.list().unwrap();
        assert_eq!((list[0].pet, list[1].pet), (false, true));
        assert_eq!(reader.pictures(true).unwrap(), [(2, tom, vec![2])]);
        assert_eq!(reader.pictures(false).unwrap(), [(1, 1, vec![1])]);
    }

    #[test]
    fn people_and_their_pictures_belong_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.db");
        let mut people = People::open(&path).unwrap();
        let reader = People::open_read_only(&path).unwrap();
        let before = reader.version().unwrap();
        let anna = people.add("Anna", false).unwrap().unwrap();
        assert_ne!(reader.version().unwrap(), before);
        assert_eq!(people.add("anna", false).unwrap().unwrap(), anna);
        let ben = people.add("Ben", false).unwrap().unwrap();
        assert!(people.rename(ben, "ANNA").is_err());
        assert!(people.rename(ben, "Benjamin").unwrap());
        assert!(!people.rename(99, "Nobody").unwrap());

        for i in 0..MOST_PICTURES + 2 {
            assert!(people.add_picture(anna, &[i as u8]).unwrap().is_some());
        }
        assert_eq!(people.add_picture(99, &[1]).unwrap(), None);
        let list = reader.list().unwrap();
        assert_eq!(list[0].pictures.len(), MOST_PICTURES as usize);
        assert_eq!(
            (list[1].name.as_str(), list[1].pictures.len()),
            ("Benjamin", 0)
        );
        let newest = *list[0].pictures.last().unwrap();
        assert_eq!(reader.picture(newest).unwrap(), Some(vec![31]));
        assert!(people.remove_picture(newest).unwrap());
        assert_eq!(reader.pictures(false).unwrap().len(), 29);

        // Nothing of a person stays, and the number is not used again.
        assert!(people.remove(anna).unwrap() && !people.remove(anna).unwrap());
        assert!(reader.pictures(false).unwrap().is_empty());
        assert!(people.add("Cyril", false).unwrap().unwrap() > ben);
    }

    #[test]
    fn a_picture_belongs_to_whoever_it_was_given_to_last() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.db");
        let mut people = People::open(&path).unwrap();
        let (anna, ben) = (
            people.add("Anna", false).unwrap().unwrap(),
            people.add("Ben", false).unwrap().unwrap(),
        );
        let whose = |people: &People| -> Vec<_> {
            let list = people.pictures(false).unwrap().into_iter();
            list.map(|(_, person, jpeg)| (person, jpeg[0])).collect()
        };
        for (person, picture) in [(anna, 1), (anna, 2), (anna, 1), (ben, 2)] {
            people.add_picture(person, &[picture]).unwrap();
        }
        assert_eq!(whose(&people), [(anna, 1), (ben, 2)]);
        // Nobody has this number, so the picture stays where it is.
        assert_eq!(people.add_picture(99, &[1]).unwrap(), None);
        assert_eq!(whose(&people), [(anna, 1), (ben, 2)]);

        // Copies from before are gone after the update.
        let copies = "INSERT INTO picture (person, jpeg) SELECT person, jpeg FROM picture; \
                      DROP TABLE refused; ALTER TABLE person DROP COLUMN pet; \
                      PRAGMA user_version = 1;";
        people.conn.execute_batch(copies).unwrap();
        assert_eq!(whose(&people).len(), 4);
        drop(people);
        let people = People::open(&path).unwrap();
        assert_eq!(whose(&people), [(anna, 1), (ben, 2)]);
    }

    #[test]
    fn a_deleted_face_is_gone_from_its_event() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.db");
        let mut people = People::open(&path).unwrap();
        let anna = people.add("Anna", false).unwrap().unwrap();
        people.refuse(1, 0).unwrap();
        people.refuse(1, 0).unwrap();
        assert_eq!(people.refused().unwrap(), HashSet::from([(1, 0)]));
        // The same number in a new database is another event.
        let mut events = [event(Some(anna), None), event(Some(anna), None)];
        events[1].start_ms = 5;
        people.name(&mut events).unwrap();
        let seen = events.map(|e| (e.recognised.face, e.recognised.name));
        assert_eq!(seen, [(false, None), (true, Some("Anna".into()))]);

        // A file of an older version that nobody has written to since.
        let old = "DROP TABLE refused; ALTER TABLE person DROP COLUMN pet; \
                   PRAGMA user_version = 2;";
        people.conn.execute_batch(old).unwrap();
        let reader = People::open_read_only(&path).unwrap();
        assert!(reader.refused().unwrap().is_empty());
        drop((people, reader));
        assert!(People::open(&path).unwrap().refused().unwrap().is_empty());
    }

    #[test]
    fn events_get_names() {
        let dir = tempfile::tempdir().unwrap();
        let mut people = People::open(&dir.path().join("known.db")).unwrap();
        let anna = people.add("Anna", false).unwrap().unwrap();
        people.name_plate("1ab o234", "Our car").unwrap();
        people.name_plate("1AB 0234", "Our new car").unwrap();
        assert_eq!(people.plates().unwrap().len(), 1);
        let mut events = [
            event(Some(anna), None),
            event(Some(77), Some("1ABO234")),
            event(None, Some("1AB0284")),
            event(None, Some("1AB0288")),
            event(None, None),
        ];
        people.name(&mut events).unwrap();
        let names: Vec<_> = events
            .iter()
            .map(|e| {
                (
                    e.recognised.name.as_deref(),
                    e.recognised.plate_name.as_deref(),
                )
            })
            .collect();
        let car = Some("Our new car");
        let expected = [
            (Some("Anna"), None),
            (None, car),
            (None, car),
            (None, None),
            (None, None),
        ];
        assert_eq!(names, expected);
        assert!(!same_plate("AB12", "AB13"), "too short for a mistake");
        // Now it could be either of two.
        people.name_plate("1AB0274", "The other car").unwrap();
        let mut events = [
            event(None, Some("1AB0284")),
            event(None, Some("1AB0274")),
            event(None, Some("1AB0374")),
        ];
        people.name(&mut events).unwrap();
        let names = events
            .each_ref()
            .map(|e| e.recognised.plate_name.as_deref());
        let other = Some("The other car");
        assert_eq!(names, [None, other, other]);
        assert!(people.forget_plate("1AB0234").unwrap());
        assert!(!people.forget_plate("1AB0234").unwrap());
    }
}
