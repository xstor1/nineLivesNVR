//! Database of events: what was seen, where and when.
//!
//! Only `analyze` writes to it. Times are wall clock time in milliseconds since
//! 1970, the same as in the index of recordings, so an event leads directly to
//! the place in the recording.

mod bookmarks;
mod describe;
mod figure;
mod log;
mod mistakes;
mod movement;
mod overview;
mod people;
mod recognised;
mod search;
mod speed;
mod status;
mod there;
mod watched;

use std::path::Path;

use config::Object;
use rusqlite::TransactionBehavior::Immediate;
use rusqlite::{Connection, OptionalExtension, Row, params, types::Value};
use serde::Serialize;

pub use bookmarks::{Bookmark, Bookmarks, LONGEST_BOOKMARK_MS};
pub use describe::{Description, MOST_SIGHTS, Sights};
pub use index::{Error, Result};
pub use log::{Deed, Entry, Log};
pub use mistakes::Mistake;
/// Something that has to be unique exists already.
pub const CONSTRAINT: rusqlite::ErrorCode = rusqlite::ErrorCode::ConstraintViolation;
pub use movement::{Movement, PART_MS, Places};
pub use overview::Mark;
pub use people::{KnownPlate, People, Person, plain_plate, same_plate};
use recognised::CLEAR;
pub use recognised::{FaceSeen, Look, PlateSeen, Recognised};
pub use search::{Examples, MOST_PICTURES, Picture};
pub use speed::Speed;
pub use status::{
    AnalyzerStatus, DescribeStatus, DetectState, DetectStatus, Histogram, RecogniseStatus,
    SearchStatus,
};
pub use there::There;
pub use watched::{Known, Span};

const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE event (
        id       INTEGER PRIMARY KEY,
        camera   TEXT    NOT NULL,
        object   TEXT    NOT NULL,
        start_ms INTEGER NOT NULL,
        last_ms  INTEGER NOT NULL,
        end_ms   INTEGER,
        score    REAL    NOT NULL,
        best_ms  INTEGER NOT NULL,
        x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL,
        zones    TEXT    NOT NULL
    );
    CREATE INDEX event_by_time ON event (start_ms, id);
    CREATE INDEX event_by_camera ON event (camera, start_ms, id);
    CREATE INDEX event_open ON event (id) WHERE end_ms IS NULL;
    CREATE TABLE point (
        event   INTEGER NOT NULL,
        time_ms INTEGER NOT NULL,
        x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL,
        score   REAL    NOT NULL,
        PRIMARY KEY (event, time_ms)
    ) WITHOUT ROWID;
    CREATE TABLE thumbnail (
        event INTEGER PRIMARY KEY,
        jpeg  BLOB NOT NULL
    );
    CREATE TABLE status (
        name TEXT PRIMARY KEY,
        json TEXT NOT NULL
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE picture (
        id    INTEGER PRIMARY KEY AUTOINCREMENT,
        event INTEGER NOT NULL,
        scene INTEGER NOT NULL,
        jpeg  BLOB    NOT NULL
    );
    CREATE INDEX picture_by_event ON picture (event);
    CREATE TABLE vector (
        event   INTEGER NOT NULL,
        picture INTEGER NOT NULL,
        scene   INTEGER NOT NULL,
        data    BLOB    NOT NULL,
        PRIMARY KEY (event, picture)
    ) WITHOUT ROWID;
    CREATE TABLE search_model (name TEXT NOT NULL);
",
    "
    CREATE TABLE sight (
        id    INTEGER PRIMARY KEY AUTOINCREMENT,
        event INTEGER NOT NULL,
        scene INTEGER NOT NULL,
        jpeg  BLOB    NOT NULL
    );
    CREATE INDEX sight_by_event ON sight (event);
    CREATE TABLE description (
        event     INTEGER PRIMARY KEY,
        text      TEXT    NOT NULL,
        confirmed INTEGER NOT NULL
    );
",
    "
    CREATE TABLE span (
        camera   TEXT    NOT NULL,
        motion   INTEGER NOT NULL,
        start_ms INTEGER NOT NULL,
        end_ms   INTEGER NOT NULL,
        PRIMARY KEY (camera, motion, start_ms)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE look (
        event INTEGER PRIMARY KEY,
        ended INTEGER NOT NULL
    );
    CREATE INDEX look_again ON look (event) WHERE NOT ended;
    CREATE TABLE face (
        event    INTEGER PRIMARY KEY,
        time_ms  INTEGER NOT NULL,
        jpeg     BLOB    NOT NULL,
        vector   BLOB    NOT NULL,
        quality  REAL    NOT NULL,
        person   INTEGER,
        likeness REAL    NOT NULL
    );
    CREATE INDEX face_by_person ON face (person);
    CREATE TABLE plate (
        event   INTEGER PRIMARY KEY,
        time_ms INTEGER NOT NULL,
        jpeg    BLOB    NOT NULL,
        text    TEXT    NOT NULL,
        sure    REAL    NOT NULL
    );
",
    // The pictures go to the end. Before the other columns they had to be read
    // whenever somebody only wanted to know who it was.
    "
    ALTER TABLE look ADD COLUMN moments TEXT NOT NULL DEFAULT '[]';
    CREATE TABLE new_face (
        event    INTEGER PRIMARY KEY,
        time_ms  INTEGER NOT NULL,
        person   INTEGER,
        likeness REAL    NOT NULL,
        quality  REAL    NOT NULL,
        vector   BLOB    NOT NULL,
        jpeg     BLOB    NOT NULL
    );
    INSERT INTO new_face SELECT event, time_ms, person, likeness, quality, vector, jpeg FROM face;
    DROP TABLE face;
    ALTER TABLE new_face RENAME TO face;
    CREATE INDEX face_by_person ON face (person);
    CREATE TABLE new_plate (
        event   INTEGER PRIMARY KEY,
        time_ms INTEGER NOT NULL,
        text    TEXT    NOT NULL,
        sure    REAL    NOT NULL,
        votes   REAL    NOT NULL,
        jpeg    BLOB    NOT NULL
    );
    INSERT INTO new_plate SELECT event, time_ms, text, sure, sure, jpeg FROM plate;
    DROP TABLE plate;
    ALTER TABLE new_plate RENAME TO plate;
",
    // Quality means something else since then, so the old ones are measured again.
    "UPDATE face SET quality = -1;",
    "
    CREATE TABLE movement (
        camera  TEXT    NOT NULL,
        time_ms INTEGER NOT NULL,
        places  BLOB    NOT NULL,
        PRIMARY KEY (camera, time_ms)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE figure (
        event   INTEGER NOT NULL,
        time_ms INTEGER NOT NULL,
        data    BLOB    NOT NULL,
        PRIMARY KEY (event, time_ms)
    ) WITHOUT ROWID;
    CREATE TABLE figured (event INTEGER PRIMARY KEY);
    CREATE TABLE figure_model (name TEXT NOT NULL);
",
    // Where something is now. The zones of an event are those in which it has been.
    "
    CREATE TABLE inside (
        event INTEGER PRIMARY KEY,
        zones TEXT NOT NULL
    );
",
    "
    CREATE TABLE speed (
        event INTEGER PRIMARY KEY,
        kmh   REAL NOT NULL,
        zone  TEXT NOT NULL
    );
",
    // The detection may change its mind, and the language model may correct it. A cat was
    // never looked at as one, and the face that was found on it is none.
    "
    CREATE TRIGGER other_look AFTER UPDATE OF object ON event
    WHEN (old.object IN ('cat', 'dog')) != (new.object IN ('cat', 'dog'))
    BEGIN
        DELETE FROM face WHERE event = new.id;
        DELETE FROM look WHERE event = new.id;
    END;
    DELETE FROM face WHERE event IN (SELECT id FROM event WHERE object IN ('cat', 'dog'));
    DELETE FROM look WHERE event IN (SELECT id FROM event WHERE object IN ('cat', 'dog'));
",
];

/// Left, top, width and height relative to the picture, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub id: i64,
    pub camera: String,
    pub object: Object,
    pub start_ms: i64,
    /// When the object was seen for the last time so far.
    pub last_ms: i64,
    /// `None` while it goes on.
    pub end_ms: Option<i64>,
    /// The highest score of all detections and where and when it was.
    pub score: f32,
    pub best_ms: i64,
    pub area: Area,
    /// Zones the object has been in, in the order of entering. One that it has left and
    /// entered again is there again. Older events have each zone once.
    pub zones: Vec<String>,
    /// If it drove through a zone whose sides are known.
    pub speed: Option<Speed>,
    /// Made later. Ignored when the event is stored.
    pub description: Option<Description>,
    /// The same holds for this.
    pub recognised: Recognised,
}

impl Event {
    /// Whether it was in any of the zones `to`, and before that in any of `from`. Empty
    /// lists do not limit anything.
    pub fn passed(&self, from: &[String], to: &[String]) -> bool {
        let mut before = from.is_empty();
        self.zones.iter().any(|zone| {
            let now = before && (to.is_empty() || to.contains(zone));
            before |= from.contains(zone);
            now
        }) || (from.is_empty() && to.is_empty())
    }
}

/// One place of the way an object took.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Point {
    pub time_ms: i64,
    #[serde(flatten)]
    pub area: Area,
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A new event or a new state of a known one.
    Event(Event),
    Point(i64, Point),
    /// The zones in which it is now, all of them.
    Inside(i64, Vec<String>),
    Thumbnail(i64, Vec<u8>),
    /// A JPEG for searching, of the object or of the whole scene (`true`).
    Picture(i64, bool, Vec<u8>),
    /// The same for the language model.
    Sight(i64, bool, Vec<u8>),
    /// New, or longer than it was.
    Span(Span),
    Movement(Movement),
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Empty lists do not limit anything.
    pub cameras: Vec<String>,
    pub objects: Vec<Object>,
    /// Events that have been in any of them.
    pub zones: Vec<String>,
    /// Only those that were in any of these before. See [`Event::passed`].
    pub came_from: Vec<String>,
    pub min_score: Option<f32>,
    /// Only what was measured and at least so fast.
    pub min_kmh: Option<f32>,
    /// Shorter events are left out.
    pub min_ms: Option<i64>,
    /// All of them have to be in the description. In small letters.
    pub words: Vec<String>,
    /// Events that overlap this time.
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    /// Events that overlap any of these times, such as the nights of a week.
    pub periods: Vec<(i64, i64)>,
    /// Without events where the language model does not see the object.
    pub hide_doubtful: bool,
    /// Events with the face of any of them.
    pub people: Vec<i64>,
    /// Events with a face that nobody has given a name. Together with `people`
    /// both are found.
    pub strangers: bool,
    /// Of the strangers only those whose face is clear.
    pub clear: bool,
    /// Events with a number plate that contains this, see [`plain_plate`].
    pub plate: Option<String>,
    /// Continues after the last event of the previous page.
    pub before: Option<(i64, i64)>,
    /// The events after this one, the oldest first.
    pub after: Option<(i64, i64)>,
    pub limit: u32,
}

const COLUMNS: &str =
    "id, camera, object, start_ms, last_ms, end_ms, score, best_ms, x, y, w, h, zones";

/// What [`event`] reads in a complete database: the columns, the description and
/// what was recognised.
fn read(described: bool, looked: bool, measured: bool) -> String {
    let description = if described {
        "(SELECT text FROM description WHERE description.event = event.id), \
         (SELECT confirmed FROM description WHERE description.event = event.id)"
    } else {
        "NULL, NULL"
    };
    let recognised = if looked {
        recognised::COLUMNS
    } else {
        recognised::NOTHING
    };
    let speed = if measured {
        speed::COLUMNS
    } else {
        speed::NOTHING
    };
    format!("{COLUMNS}, {description}, {recognised}, {speed}")
}

fn area(row: &Row<'_>, first: usize) -> Result<Area> {
    Ok(Area {
        x: row.get(first)?,
        y: row.get(first + 1)?,
        w: row.get(first + 2)?,
        h: row.get(first + 3)?,
    })
}

fn event(row: &Row<'_>) -> Result<Event> {
    let object: String = row.get(2)?;
    let zones: String = row.get(12)?;
    let text: Option<String> = row.get(13)?;
    let confirmed: Option<bool> = row.get(14)?;
    Ok(Event {
        id: row.get(0)?,
        camera: row.get(1)?,
        object: Object::from_name(&object)
            .ok_or_else(|| Error::InvalidParameterName(format!("unknown object {object:?}")))?,
        start_ms: row.get(3)?,
        last_ms: row.get(4)?,
        end_ms: row.get(5)?,
        score: row.get(6)?,
        best_ms: row.get(7)?,
        area: area(row, 8)?,
        zones: serde_json::from_str(&zones).unwrap_or_default(),
        speed: speed::speed(row, 18)?,
        description: text
            .zip(confirmed)
            .map(|(text, confirmed)| Description { text, confirmed }),
        recognised: recognised::recognised(row, 15)?,
    })
}

/// The description in small letters, every word between spaces.
const WORDS: &str = "lower(' ' || replace(replace(replace(replace(replace(replace(d.text, \
     '.', ' '), ',', ' '), '-', ' '), '''', ' '), ';', ' '), ':', ' ') || ' ')";

/// The filter as a condition in SQL, except for the limit.
fn terms(filter: &Filter) -> (String, Vec<Value>) {
    let mut terms = vec!["1".to_owned()];
    let mut values: Vec<Value> = Vec::new();
    let mut one_of = |column: &str, list: Vec<String>| {
        if !list.is_empty() {
            terms.push(format!("{column} IN ({})", vec!["?"; list.len()].join(",")));
            values.extend(list.into_iter().map(Value::from));
        }
    };
    one_of("camera", filter.cameras.clone());
    let objects = filter.objects.iter().map(|o| o.name().to_owned());
    one_of("object", objects.collect());
    if !filter.came_from.is_empty() {
        let list = |names: &[String]| vec!["?"; names.len()].join(",");
        let to = match filter.zones.as_slice() {
            [] => String::new(),
            zones => format!("AND b.value IN ({})", list(zones)),
        };
        terms.push(format!(
            "EXISTS (SELECT 1 FROM json_each(zones) a JOIN json_each(zones) b ON a.key < b.key \
             WHERE a.value IN ({}) {to})",
            list(&filter.came_from)
        ));
        let names = filter.came_from.iter().chain(&filter.zones);
        values.extend(names.cloned().map(Value::from));
    } else if !filter.zones.is_empty() {
        let places = vec!["?"; filter.zones.len()].join(",");
        terms.push(format!(
            "EXISTS (SELECT 1 FROM json_each(zones) WHERE value IN ({places}))"
        ));
        values.extend(filter.zones.iter().cloned().map(Value::from));
    }
    if let Some(ms) = filter.min_ms {
        terms.push("last_ms - start_ms >= ?".into());
        values.push(ms.into());
    }
    if !filter.periods.is_empty() {
        let one = "(last_ms >= ? AND start_ms < ?)";
        let any = vec![one; filter.periods.len()].join(" OR ");
        terms.push(format!("({any})"));
        for (from, to) in &filter.periods {
            values.extend([(*from).into(), (*to).into()]);
        }
    }
    for word in &filter.words {
        // Whole words, also with an "s": "car" should not find "carrying".
        terms.push(format!(
            "EXISTS (SELECT 1 FROM description d WHERE d.event = event.id AND \
             (instr({WORDS}, ?) OR instr({WORDS}, ?)))"
        ));
        values.push(format!(" {word} ").into());
        values.push(format!(" {word}s ").into());
    }
    if let Some(score) = filter.min_score {
        terms.push("score >= ?".into());
        values.push(f64::from(score).into());
    }
    if let Some(kmh) = filter.min_kmh {
        let fast = "SELECT 1 FROM speed WHERE speed.event = event.id AND kmh >= ?";
        terms.push(format!("EXISTS ({fast})"));
        values.push(f64::from(kmh).into());
    }
    if let Some(from) = filter.from_ms {
        terms.push("last_ms >= ?".into());
        values.push(from.into());
    }
    if let Some(to) = filter.to_ms {
        terms.push("start_ms < ?".into());
        values.push(to.into());
    }
    if filter.hide_doubtful {
        let doubtful = "SELECT 1 FROM description d WHERE d.event = event.id AND NOT d.confirmed";
        terms.push(format!("NOT EXISTS ({doubtful})"));
    }
    if !filter.people.is_empty() || filter.strangers {
        let places = vec!["?"; filter.people.len()].join(",");
        let stranger = match (filter.strangers, filter.clear) {
            (true, true) => format!(" OR (person IS NULL AND quality >= {CLEAR})"),
            (true, false) => " OR person IS NULL".to_owned(),
            (false, _) => String::new(),
        };
        terms.push(format!(
            "EXISTS (SELECT 1 FROM face WHERE face.event = event.id \
             AND (person IN ({places}){stranger}))"
        ));
        values.extend(filter.people.iter().copied().map(Value::from));
    }
    if let Some(plate) = &filter.plate {
        let plain = recognised::PLAIN;
        terms.push(format!(
            "EXISTS (SELECT 1 FROM plate WHERE plate.event = event.id AND instr({plain}, ?))"
        ));
        values.push(plate.clone().into());
    }
    if let Some((start_ms, id)) = filter.before {
        terms.push("(start_ms, id) < (?, ?)".into());
        values.extend([start_ms.into(), id.into()]);
    }
    if let Some((start_ms, id)) = filter.after {
        terms.push("(start_ms, id) > (?, ?)".into());
        values.extend([start_ms.into(), id.into()]);
    }
    (terms.join(" AND "), values)
}

pub struct Events {
    conn: Connection,
}

impl Events {
    pub fn open(path: &Path) -> Result<Self> {
        index::open(path, MIGRATIONS).map(|conn| Self { conn })
    }
    pub fn open_read_only(path: &Path) -> Result<Self> {
        index::open_read_only(path).map(|conn| Self { conn })
    }

    /// Only the analysis brings the database up to date. Until it does, the list
    /// of events works as before.
    fn has(&self, table: &str) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = ?)";
        self.conn
            .prepare_cached(sql)?
            .query_row([table], |row| row.get(0))
    }
    fn read(&self) -> Result<String> {
        let has = |table| self.has(table);
        Ok(read(has("description")?, has("face")?, has("speed")?))
    }

    pub fn next_id(&self) -> Result<i64> {
        let sql = "SELECT coalesce(max(id), 0) + 1 FROM event";
        self.conn.query_row(sql, [], |r| r.get(0))
    }

    /// Ends events that a crash or a power failure left open.
    pub fn end_unfinished(&self) -> Result<usize> {
        self.conn.execute("DELETE FROM inside", [])?;
        let sql = "UPDATE event SET end_ms = last_ms WHERE end_ms IS NULL";
        self.conn.execute(sql, [])
    }

    pub fn apply(&mut self, changes: &[Change]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for change in changes {
            match change {
                Change::Event(e) => {
                    let zones = serde_json::to_string(&e.zones).unwrap_or_else(|_| "[]".into());
                    let a = e.area;
                    // Once the language model has seen it, the kind is no longer up
                    // to the detection, which would only repeat its mistake.
                    tx.prepare_cached(&format!(
                        "INSERT INTO event ({COLUMNS}) \
                         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?) \
                         ON CONFLICT (id) DO UPDATE SET \
                         object = CASE WHEN EXISTS \
                             (SELECT 1 FROM description WHERE event = excluded.id) \
                             THEN object ELSE excluded.object END, \
                         camera = excluded.camera, start_ms = excluded.start_ms, \
                         last_ms = excluded.last_ms, end_ms = excluded.end_ms, \
                         score = excluded.score, best_ms = excluded.best_ms, \
                         x = excluded.x, y = excluded.y, w = excluded.w, h = excluded.h, \
                         zones = excluded.zones"
                    ))?
                    .execute(params![
                        e.id,
                        e.camera,
                        e.object.name(),
                        e.start_ms,
                        e.last_ms,
                        e.end_ms,
                        e.score,
                        e.best_ms,
                        a.x,
                        a.y,
                        a.w,
                        a.h,
                        zones
                    ])?;
                    speed::save(&tx, e.id, e.speed.as_ref())?;
                    if e.end_ms.is_none() {
                        // It goes on after all, so it is looked at once more.
                        let sql = "UPDATE look SET ended = 0 WHERE event = ? AND ended";
                        tx.prepare_cached(sql)?.execute([e.id])?;
                    } else {
                        there::forget(&tx, e.id)?;
                    }
                }
                Change::Inside(event, zones) => there::save(&tx, *event, zones)?,
                Change::Point(event, p) => {
                    let a = p.area;
                    tx.prepare_cached("INSERT OR REPLACE INTO point VALUES (?,?,?,?,?,?,?)")?
                        .execute(params![event, p.time_ms, a.x, a.y, a.w, a.h, p.score])?;
                }
                Change::Thumbnail(event, jpeg) => {
                    tx.prepare_cached("INSERT OR REPLACE INTO thumbnail VALUES (?,?)")?
                        .execute(params![event, jpeg])?;
                }
                Change::Picture(event, scene, jpeg) => {
                    let sql = "INSERT INTO picture (event, scene, jpeg) VALUES (?,?,?)";
                    tx.prepare_cached(sql)?
                        .execute(params![event, scene, jpeg])?;
                }
                Change::Span(s) => {
                    tx.prepare_cached("INSERT OR REPLACE INTO span VALUES (?,?,?,?)")?
                        .execute(params![s.camera, s.motion, s.start_ms, s.end_ms])?;
                }
                Change::Movement(m) => m.save(&tx)?,
                Change::Sight(event, scene, jpeg) => {
                    let sql = "INSERT INTO sight (event, scene, jpeg) VALUES (?,?,?)";
                    tx.prepare_cached(sql)?
                        .execute(params![event, scene, jpeg])?;
                }
            }
        }
        tx.commit()
    }

    /// `None` if nothing can fit.
    fn terms(&self, filter: &Filter) -> Result<Option<(String, Vec<Value>)>> {
        let recognised = !filter.people.is_empty() || filter.strangers || filter.plate.is_some();
        if recognised && !self.has("face")? {
            return Ok(None);
        }
        if filter.min_kmh.is_some() && !self.has("speed")? {
            return Ok(None);
        }
        if self.has("description")? {
            return Ok(Some(terms(filter)));
        }
        let filter = Filter {
            hide_doubtful: false,
            ..filter.clone()
        };
        Ok(filter.words.is_empty().then(|| terms(&filter)))
    }

    /// When the oldest event began.
    pub fn first_ms(&self) -> Result<Option<i64>> {
        let sql = "SELECT min(start_ms) FROM event";
        self.conn.query_row(sql, [], |row| row.get(0))
    }

    /// The newest events first.
    pub fn list(&self, filter: &Filter) -> Result<Vec<Event>> {
        let Some((terms, mut values)) = self.terms(filter)? else {
            return Ok(Vec::new());
        };
        let order = if filter.after.is_some() {
            "ASC"
        } else {
            "DESC"
        };
        values.push(i64::from(filter.limit).into());
        let sql = format!(
            "SELECT {} FROM event WHERE {terms} ORDER BY start_ms {order}, id {order} LIMIT ?",
            self.read()?
        );
        self.conn
            .prepare_cached(&sql)?
            .query_map(rusqlite::params_from_iter(values), event)?
            .collect()
    }

    pub fn get(&self, id: i64) -> Result<Option<Event>> {
        let sql = format!("SELECT {} FROM event WHERE id = ?", self.read()?);
        self.conn.query_row(&sql, [id], event).optional()
    }

    /// How many events began after this moment, at most `limit`. Those that the
    /// language model doubts do not count, nor do those of other cameras than these.
    pub fn count_since(&self, ms: i64, limit: u32, cameras: Option<&[String]>) -> Result<u32> {
        let doubt = if self.has("description")? {
            "AND NOT EXISTS (SELECT 1 FROM description WHERE event = event.id AND confirmed = 0)"
        } else {
            ""
        };
        let sql = format!(
            "SELECT count(*) FROM (SELECT 1 FROM event WHERE start_ms > ?1 {doubt} \
             AND (?3 IS NULL OR camera IN (SELECT value FROM json_each(?3))) LIMIT ?2)"
        );
        let cameras = cameras.map(|c| serde_json::json!(c).to_string());
        self.conn
            .prepare_cached(&sql)?
            .query_row((ms, limit, cameras), |r| r.get(0))
    }

    /// Events that were added after this one, in that order.
    pub fn since(&self, id: i64, limit: u32) -> Result<Vec<Event>> {
        let read = self.read()?;
        let sql = format!("SELECT {read} FROM event WHERE id > ? ORDER BY id LIMIT ?");
        self.conn
            .prepare_cached(&sql)?
            .query_map((id, limit), event)?
            .collect()
    }

    pub fn points(&self, id: i64) -> Result<Vec<Point>> {
        let sql = "SELECT time_ms, x, y, w, h, score FROM point WHERE event = ? ORDER BY time_ms";
        let read = |row: &Row<'_>| {
            Ok(Point {
                time_ms: row.get(0)?,
                area: area(row, 1)?,
                score: row.get(5)?,
            })
        };
        self.conn
            .prepare_cached(sql)?
            .query_map([id], read)?
            .collect()
    }

    pub fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>> {
        let sql = "SELECT jpeg FROM thumbnail WHERE event = ?";
        self.conn.query_row(sql, [id], |r| r.get(0)).optional()
    }

    /// Deletes at most `limit` finished events older than the given time.
    pub fn forget_before(&mut self, time_ms: i64, limit: u32) -> Result<usize> {
        // It reads first. Without this another writer in between would make it fail.
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        let ids: Vec<i64> = tx
            .prepare_cached(
                "SELECT id FROM event WHERE start_ms < ? AND end_ms IS NOT NULL \
                 ORDER BY start_ms LIMIT ?",
            )?
            .query_map(params![time_ms, limit], |r| r.get(0))?
            .collect::<Result<_>>()?;
        for sql in [
            "DELETE FROM point WHERE event = ?",
            "DELETE FROM thumbnail WHERE event = ?",
            "DELETE FROM picture WHERE event = ?",
            "DELETE FROM vector WHERE event = ?",
            "DELETE FROM sight WHERE event = ?",
            "DELETE FROM description WHERE event = ?",
            "DELETE FROM look WHERE event = ?",
            "DELETE FROM face WHERE event = ?",
            "DELETE FROM plate WHERE event = ?",
            "DELETE FROM figure WHERE event = ?",
            "DELETE FROM figured WHERE event = ?",
            "DELETE FROM speed WHERE event = ?",
            "DELETE FROM event WHERE id = ?",
        ] {
            let mut statement = tx.prepare_cached(sql)?;
            for id in &ids {
                statement.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(ids.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: i64, camera: &str, object: Object, start_ms: i64) -> Event {
        Event {
            id,
            camera: camera.into(),
            object,
            start_ms,
            last_ms: start_ms + 500,
            end_ms: Some(start_ms + 500),
            score: 0.75,
            best_ms: start_ms + 100,
            area: Area {
                x: 0.1,
                y: 0.2,
                w: 0.3,
                h: 0.4,
            },
            zones: vec!["gate \"A\"".into()],
            speed: None,
            description: None,
            recognised: crate::Recognised::default(),
        }
    }

    fn open() -> (tempfile::TempDir, Events) {
        let dir = tempfile::tempdir().unwrap();
        let events = Events::open(&dir.path().join("events.db")).unwrap();
        (dir, events)
    }

    #[test]
    fn the_direction_is_the_order_of_the_zones() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("e.db")).unwrap();
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|z| (*z).into()).collect() };
        let ways: [&[&str]; 6] = [
            &[],
            &["street"],
            &["street", "yard"],
            &["yard", "street"],
            &["street", "steps", "yard"],
            &["street", "yard", "street"],
        ];
        let all: Vec<_> = (0..)
            .zip(ways)
            .map(|(id, way)| Event {
                zones: names(way),
                ..sample(id, "cam", Object::Person, 1000 + id)
            })
            .collect();
        let changes: Vec<_> = all.iter().cloned().map(Change::Event).collect();
        db.apply(&changes).unwrap();
        let cases: [(&[&str], &[&str], &[i64]); 7] = [
            (&[], &[], &[0, 1, 2, 3, 4, 5]),
            (&[], &["yard"], &[2, 3, 4, 5]),
            (&["street"], &["yard"], &[2, 4, 5]),
            (&["yard"], &["street"], &[3, 5]),
            (&["steps"], &["street"], &[]),
            (&["yard", "steps"], &["street", "yard"], &[3, 4, 5]),
            (&["street"], &[], &[2, 4, 5]),
        ];
        for (from, to, expected) in cases {
            let filter = Filter {
                zones: names(to),
                came_from: names(from),
                limit: 10,
                ..Filter::default()
            };
            let mut found: Vec<_> = db.list(&filter).unwrap().iter().map(|e| e.id).collect();
            found.sort_unstable();
            assert_eq!(found, expected, "{from:?} {to:?}");
            let passed = all.iter().filter(|e| e.passed(&names(from), &names(to)));
            let passed: Vec<_> = passed.map(|e| e.id).collect();
            assert_eq!(passed, expected, "{from:?} {to:?}");
        }
    }

    #[test]
    fn a_database_without_descriptions_can_be_read() {
        let (dir, mut events) = open();
        events
            .apply(&[Change::Event(sample(1, "gate", Object::Dog, 1000))])
            .unwrap();
        let drop = "DROP TABLE face; DROP TABLE plate; DROP TABLE look;";
        events.conn.execute_batch(drop).unwrap();
        let old = Events::open_read_only(&dir.path().join("events.db")).unwrap();
        let mut faces = Filter {
            limit: 10,
            ..Filter::default()
        };
        assert_eq!(old.list(&faces).unwrap().len(), 1);
        faces.strangers = true;
        assert!(old.list(&faces).unwrap().is_empty());
        let drop = "DROP TABLE description; DROP TABLE sight;";
        events.conn.execute_batch(drop).unwrap();
        let old = Events::open_read_only(&dir.path().join("events.db")).unwrap();
        let all = Filter {
            limit: 10,
            hide_doubtful: true,
            ..Filter::default()
        };
        assert_eq!(old.list(&all).unwrap().len(), 1);
        assert_eq!(old.get(1).unwrap().unwrap().description, None);
    }

    #[test]
    fn events_come_back_as_they_were_saved() {
        let (dir, mut events) = open();
        assert_eq!(events.next_id().unwrap(), 1);
        let mut e = sample(1, "gate", Object::Dog, 1000);
        e.end_ms = None;
        let point = |t| Point {
            time_ms: t,
            area: e.area,
            score: 0.5,
        };
        events
            .apply(&[
                Change::Event(e.clone()),
                Change::Point(1, point(1200)),
                Change::Point(1, point(1000)),
                Change::Thumbnail(1, vec![1, 2, 3]),
            ])
            .unwrap();
        let reader = Events::open_read_only(&dir.path().join("events.db")).unwrap();
        assert_eq!(reader.get(1).unwrap(), Some(e.clone()));
        assert_eq!(reader.points(1).unwrap(), [point(1000), point(1200)]);
        assert_eq!(reader.thumbnail(1).unwrap(), Some(vec![1, 2, 3]));
        assert_eq!(reader.get(2).unwrap(), None);
        // After a crash the event ends when the object was last seen.
        assert_eq!(events.end_unfinished().unwrap(), 1);
        assert_eq!(reader.get(1).unwrap().unwrap().end_ms, Some(1500));
        assert_eq!(events.next_id().unwrap(), 2);
    }

    #[test]
    fn filters_and_pages_fit_together() {
        let (_dir, mut events) = open();
        let changes: Vec<_> = (0..20)
            .map(|i| {
                let camera = if i % 2 == 0 { "a" } else { "b" };
                let object = if i % 5 == 0 {
                    Object::Car
                } else {
                    Object::Person
                };
                // Two events at a time share a start.
                Change::Event(sample(i, camera, object, i / 2 * 1000))
            })
            .collect();
        events.apply(&changes).unwrap();
        let ids =
            |f: &Filter| -> Vec<i64> { events.list(f).unwrap().iter().map(|e| e.id).collect() };
        let mut filter = Filter {
            limit: 7,
            ..Filter::default()
        };
        let mut all = Vec::new();
        loop {
            let page = events.list(&filter).unwrap();
            let Some(last) = page.last() else { break };
            filter.before = Some((last.start_ms, last.id));
            all.extend(page.iter().map(|e| e.id));
        }
        assert_eq!(all, (0..20).rev().collect::<Vec<_>>());

        let base = Filter {
            limit: 100,
            ..Filter::default()
        };
        let cars = Filter {
            cameras: vec!["a".into()],
            objects: vec![Object::Car, Object::Cat],
            ..base.clone()
        };
        assert_eq!(ids(&cars), [10, 0]);
        // Events that merely reach into the time are included.
        let time = Filter {
            from_ms: Some(2500),
            to_ms: Some(4000),
            ..base.clone()
        };
        assert_eq!(ids(&time), [7, 6, 5, 4]);
        let zone = |name: &str| Filter {
            zones: vec![name.into(), "other".into()],
            ..base.clone()
        };
        assert_eq!(ids(&zone("gate \"A\"")).len(), 20);
        assert!(ids(&zone("gate")).is_empty());
        assert!(
            ids(&Filter {
                min_score: Some(0.8),
                ..base.clone()
            })
            .is_empty()
        );
    }

    #[test]
    fn old_events_are_forgotten_completely() {
        let (_dir, mut events) = open();
        let mut open_event = sample(3, "a", Object::Cat, 0);
        open_event.end_ms = None;
        let area = Area::default();
        events
            .apply(&[
                Change::Event(sample(1, "a", Object::Cat, 1000)),
                Change::Point(
                    1,
                    Point {
                        time_ms: 1000,
                        area,
                        score: 0.5,
                    },
                ),
                Change::Thumbnail(1, vec![1]),
                Change::Event(sample(2, "a", Object::Cat, 5000)),
                Change::Event(open_event),
            ])
            .unwrap();
        assert_eq!(events.forget_before(5000, 100).unwrap(), 1);
        assert_eq!(events.get(1).unwrap(), None);
        assert!(events.points(1).unwrap().is_empty());
        assert_eq!(events.thumbnail(1).unwrap(), None);
        assert!(events.get(2).unwrap().is_some() && events.get(3).unwrap().is_some());
    }
}
