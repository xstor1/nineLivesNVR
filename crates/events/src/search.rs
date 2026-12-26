//! Finding events by what can be seen in them.
//!
//! A model turns pictures and questions into vectors, and pictures that fit a
//! question get similar ones. Pictures wait in the database until there is time
//! for that, so nothing is lost by a restart.

use std::collections::HashMap;

use rusqlite::TransactionBehavior::Immediate;
use rusqlite::{params, params_from_iter};

use crate::{Event, Events, Filter, Result, event};

/// Pictures waiting to be understood. With about 15 kB each this is 300 MB.
pub const MOST_PICTURES: u32 = 20_000;
/// A question may be about the surroundings, but an object that fits is better
/// than one that merely was at a place that fits.
const SCENE: f32 = 0.9;
/// How much an example of what is not meant counts. Measured with a real home, see
/// `examples/alike_quality.rs`; more or less than that finds less.
const AGAINST: f32 = 0.5;
/// How much the figure of a person counts beside what the model for searching sees: so
/// much that both have the same say, measured in the same home. Half or twice as much
/// finds nearly the same.
const FIGURE: f32 = 0.5;
/// How alike the figures of two people on different cameras are on average. Who was not
/// looked at gets that, so it is neither better nor worse for them.
const STRANGERS: f32 = 0.35;

/// A picture that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub id: i64,
    pub event: i64,
    /// The whole picture of the camera, not only the object.
    pub scene: bool,
    pub jpeg: Vec<u8>,
}

/// What somebody is looking for, shown instead of described.
#[derive(Debug, Clone, Default)]
pub struct Examples {
    /// Events with it.
    pub like: Vec<i64>,
    /// Events that look like it and are something else.
    pub unlike: Vec<i64>,
    /// What the model made of a picture that belongs to no event.
    pub look: Option<Vec<f32>>,
}

/// Numbers as bytes, with the scale in front. The loss is far below the
/// differences between pictures.
pub(crate) fn pack(vector: &[f32]) -> Vec<u8> {
    let largest = vector.iter().fold(0.0_f32, |most, v| most.max(v.abs()));
    let scale = if largest > 0.0 { largest / 127.0 } else { 1.0 };
    let mut bytes = scale.to_le_bytes().to_vec();
    bytes.extend(vector.iter().map(|v| (v / scale).round() as i8 as u8));
    bytes
}

/// Similarity of a stored vector and a question. `None` if they do not belong
/// together.
fn likeness(stored: &[u8], question: &[f32]) -> Option<f32> {
    let (scale, numbers) = stored.split_first_chunk::<4>()?;
    if numbers.len() != question.len() {
        return None;
    }
    // Small groups let the compiler use wide registers.
    let mut sums = [0.0_f32; 16];
    let (numbers, last_numbers) = numbers.as_chunks::<16>();
    let (questions, last_questions) = question.as_chunks::<16>();
    let rest = last_numbers.iter().zip(last_questions);
    let rest: f32 = rest.map(|(n, q)| f32::from(*n as i8) * q).sum();
    for (n, q) in numbers.iter().zip(questions) {
        for ((sum, n), q) in sums.iter_mut().zip(n).zip(q) {
            *sum += f32::from(*n as i8) * q;
        }
    }
    Some(f32::from_le_bytes(*scale) * (rest + sums.iter().sum::<f32>()))
}

/// The opposite of [`pack`].
fn unpack(stored: &[u8]) -> Option<Vec<f32>> {
    let (scale, numbers) = stored.split_first_chunk::<4>()?;
    let scale = f32::from_le_bytes(*scale);
    Some(
        numbers
            .iter()
            .map(|n| f32::from(*n as i8) * scale)
            .collect(),
    )
}

/// One direction between all of them. `None` if there is none.
fn middle(vectors: &[Vec<f32>]) -> Option<Vec<f32>> {
    let (first, others) = vectors.split_first()?;
    let mut sum = first.clone();
    for vector in others.iter().filter(|v| v.len() == first.len()) {
        sum.iter_mut().zip(vector).for_each(|(s, v)| *s += v);
    }
    let length = sum.iter().map(|v| v * v).sum::<f32>().sqrt();
    (length > 0.0).then(|| sum.into_iter().map(|v| v / length).collect())
}

/// What is wanted without what is not. `None` without an example of what is wanted.
fn between(wanted: &[Vec<f32>], other: &[Vec<f32>]) -> Option<Vec<f32>> {
    let mut question = middle(wanted)?;
    if let Some(other) = middle(other) {
        let pairs = question.iter_mut().zip(&other);
        pairs.for_each(|(q, o)| *q -= AGAINST * o);
        // Examples for both sides that look the same leave nothing.
        question = middle(&[question]).unwrap_or_default();
    }
    Some(question)
}

/// The numbers of the object of an event, and those of its figure.
const LOOKS: &str = "SELECT data FROM vector WHERE event = ? AND NOT scene";
const FIGURES: &str = "SELECT data FROM figure WHERE event = ?";

impl Events {
    /// Vectors of different models cannot be compared. After a change all are
    /// made again from the thumbnails, the only pictures that are kept.
    pub fn use_model(&mut self, model: &str) -> Result<bool> {
        let tx = self.conn.transaction_with_behavior(Immediate)?;
        let same = "SELECT EXISTS (SELECT 1 FROM search_model WHERE name = ?)";
        if tx.query_row(same, [model], |r| r.get(0))? {
            return Ok(false);
        }
        tx.execute("DELETE FROM search_model", [])?;
        tx.execute("INSERT INTO search_model VALUES (?)", [model])?;
        tx.execute("DELETE FROM vector", [])?;
        tx.execute(
            "INSERT INTO picture (event, scene, jpeg) \
             SELECT event, 0, x'' FROM thumbnail WHERE event NOT IN (SELECT event FROM picture) \
             ORDER BY event DESC LIMIT max(0, ? - (SELECT count(*) FROM picture))",
            [MOST_PICTURES],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Pictures to be understood next, the newest first: people look for those.
    pub fn pictures(&self, most: u32) -> Result<Vec<Picture>> {
        // An empty one stands for the thumbnail.
        let sql = "SELECT id, event, scene, CASE length(jpeg) WHEN 0 THEN \
                   coalesce((SELECT t.jpeg FROM thumbnail t WHERE t.event = picture.event), x'') \
                   ELSE jpeg END FROM picture ORDER BY event DESC, id DESC LIMIT ?";
        let read = |row: &rusqlite::Row<'_>| {
            Ok(Picture {
                id: row.get(0)?,
                event: row.get(1)?,
                scene: row.get(2)?,
                jpeg: row.get(3)?,
            })
        };
        self.conn
            .prepare_cached(sql)?
            .query_map([most], read)?
            .collect()
    }

    pub fn pictures_waiting(&self) -> Result<u32> {
        self.conn
            .query_row("SELECT count(*) FROM picture", [], |r| r.get(0))
    }

    /// Drops pictures of the oldest events if there are too many. Returns how many.
    pub fn limit_pictures(&self, most: u32) -> Result<usize> {
        let sql = "DELETE FROM picture WHERE id IN \
                   (SELECT id FROM picture ORDER BY event DESC, id DESC LIMIT -1 OFFSET ?)";
        self.conn.execute(sql, [most])
    }

    /// Replaces pictures by what the model made of them. Without a vector the
    /// picture could not be read and is only removed.
    pub fn understood(&mut self, pictures: &[(Picture, Option<Vec<f32>>)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (picture, vector) in pictures {
            tx.prepare_cached("DELETE FROM picture WHERE id = ?")?
                .execute([picture.id])?;
            if let Some(vector) = vector {
                // The event may have been deleted in the meantime.
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO vector (event, picture, scene, data) \
                     SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM event WHERE id = ?1)",
                )?
                .execute(params![
                    picture.event,
                    picture.id,
                    picture.scene,
                    pack(vector)
                ])?;
            }
        }
        tx.commit()
    }

    /// Events that fit the filter, those most similar to the question first.
    /// Compares every vector: exact, always up to date, and quick enough for
    /// hundreds of thousands.
    pub fn find(&self, filter: &Filter, question: &[f32]) -> Result<Vec<(Event, f32)>> {
        self.closest(filter, question, None)
    }

    /// Events whose object looks most like the examples, which are left out.
    /// `None` if no picture of what is wanted has been understood.
    pub fn alike(&self, filter: &Filter, by: &Examples) -> Result<Option<Vec<(Event, f32)>>> {
        // Every example counts the same, however many pictures there are of it.
        let mut wanted = self.looks(LOOKS, &by.like)?;
        wanted.extend(by.look.clone());
        let Some(question) = between(&wanted, &self.looks(LOOKS, &by.unlike)?) else {
            return Ok(None);
        };
        self.closest(filter, &question, Some(by)).map(Some)
    }

    /// How alike the figures of other people are to the examples, by event.
    fn figures(&self, filter: &Filter, by: &Examples) -> Result<HashMap<i64, f32>> {
        let mut found = HashMap::new();
        if !self.has("figure")? {
            return Ok(found);
        }
        let wanted = self.looks(FIGURES, &by.like)?;
        let Some(question) = between(&wanted, &self.looks(FIGURES, &by.unlike)?) else {
            return Ok(found);
        };
        let Some((terms, values)) = self.terms(filter)? else {
            return Ok(found);
        };
        let sql = format!(
            "SELECT figure.event, figure.data FROM {} WHERE {terms}",
            with_events("figure", filter)
        );
        let mut statement = self.conn.prepare_cached(&sql)?;
        let mut rows = statement.query(params_from_iter(values))?;
        while let Some(row) = rows.next()? {
            if let Some(score) = likeness(row.get_ref(1)?.as_blob()?, &question) {
                let most: &mut f32 = found.entry(row.get(0)?).or_insert(score);
                *most = most.max(score);
            }
        }
        Ok(found)
    }

    /// How each of these events looks, if somebody has looked.
    fn looks(&self, sql: &str, ids: &[i64]) -> Result<Vec<Vec<f32>>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut all = Vec::new();
        for id in ids {
            let mut rows = statement.query([id])?;
            let mut looks = Vec::new();
            while let Some(row) = rows.next()? {
                looks.extend(unpack(row.get_ref(0)?.as_blob()?));
            }
            all.extend(middle(&looks));
        }
        Ok(all)
    }

    /// With examples only objects count: at the same place, everybody has the same
    /// surroundings.
    fn closest(
        &self,
        filter: &Filter,
        question: &[f32],
        by: Option<&Examples>,
    ) -> Result<Vec<(Event, f32)>> {
        let Some((terms, values)) = self.terms(filter)? else {
            return Ok(Vec::new());
        };
        let sql = format!(
            "SELECT vector.event, vector.scene, vector.data FROM {} \
             WHERE {terms} ORDER BY event.id",
            with_events("vector", filter)
        );
        let mut statement = self.conn.prepare_cached(&sql)?;
        let mut rows = statement.query(params_from_iter(values))?;
        let mut best: Vec<(i64, f32)> = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let scene: bool = row.get(1)?;
            if by.is_some_and(|by| scene || by.like.contains(&id) || by.unlike.contains(&id)) {
                continue;
            }
            let data = row.get_ref(2)?.as_blob()?;
            let Some(score) = likeness(data, question) else {
                continue;
            };
            let score = if scene { score * SCENE } else { score };
            match best.last_mut() {
                Some((last, most)) if *last == id => *most = most.max(score),
                _ => best.push((id, score)),
            }
        }
        if let Some(by) = by {
            let figures = self.figures(filter, by)?;
            if !figures.is_empty() {
                for (id, score) in &mut best {
                    *score += FIGURE * (figures.get(id).unwrap_or(&STRANGERS) - STRANGERS);
                }
            }
        }
        best.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
        best.truncate(filter.limit as usize);
        let sql = format!("SELECT {} FROM event WHERE id = ?", self.read()?);
        let mut statement = self.conn.prepare_cached(&sql)?;
        best.into_iter()
            .map(|(id, score)| Ok((statement.query_row([id], event)?, score)))
            .collect()
    }
}

/// This table together with the events it belongs to.
fn with_events(table: &str, filter: &Filter) -> String {
    if filter.from_ms.is_some() || !filter.periods.is_empty() {
        // The numbers are large, so those of other times should not even be read. SQLite
        // cannot know how few are left. In the order of the events nothing has to be sorted.
        format!("event NOT INDEXED CROSS JOIN {table} ON {table}.event = event.id")
    } else {
        format!("{table} JOIN event ON event.id = {table}.event")
    }
}

#[cfg(test)]
mod tests {
    use config::Object;

    use super::*;
    use crate::{Area, Change};

    fn seen(id: i64, camera: &str) -> Change {
        Change::Event(Event {
            id,
            camera: camera.into(),
            object: Object::Person,
            start_ms: id * 1000,
            last_ms: id * 1000 + 500,
            end_ms: Some(id * 1000 + 500),
            score: 0.8,
            best_ms: id * 1000,
            area: Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: crate::Recognised::default(),
        })
    }

    fn picture(event: i64, scene: bool) -> Change {
        Change::Picture(event, scene, vec![event as u8])
    }

    /// Points in one of 20 directions, a little to the side.
    fn towards(direction: usize) -> Vec<f32> {
        let mut vector = [0.1_f32; 20];
        vector[direction] = 0.9;
        let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        vector.iter().map(|v| v / length).collect()
    }

    fn open(dir: &tempfile::TempDir) -> Events {
        Events::open(&dir.path().join("e.db")).unwrap()
    }

    fn understand(events: &mut Events, directions: impl Fn(&Picture) -> Option<usize>) {
        let pictures = events.pictures(100).unwrap();
        let results: Vec<_> = pictures
            .into_iter()
            .map(|p| {
                let vector = directions(&p).map(towards);
                (p, vector)
            })
            .collect();
        events.understood(&results).unwrap();
    }

    const ALL: Filter = Filter {
        cameras: vec![],
        objects: vec![],
        zones: vec![],
        came_from: vec![],
        min_score: None,
        min_kmh: None,
        min_ms: None,
        words: vec![],
        from_ms: None,
        to_ms: None,
        periods: vec![],
        hide_doubtful: false,
        people: vec![],
        strangers: false,
        clear: false,
        plate: None,
        before: None,
        after: None,
        limit: 10,
    };

    fn ids(found: &[(Event, f32)]) -> Vec<i64> {
        found.iter().map(|(e, _)| e.id).collect()
    }

    #[test]
    fn packing_keeps_likeness() {
        let (a, b) = (towards(3), towards(17));
        assert!((likeness(&pack(&a), &a).unwrap() - 1.0).abs() < 0.01);
        let exact: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
        assert!((likeness(&pack(&a), &b).unwrap() - exact).abs() < 0.01);
        assert_eq!(likeness(&pack(&a), &a[..19]), None);
        assert_eq!(likeness(&[1, 2], &a), None);
        assert_eq!(likeness(&pack(&[0.0; 20]), &a), Some(0.0));
    }

    #[test]
    fn finds_the_most_similar_event_within_the_filter() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        let changes = [
            seen(1, "gate"),
            seen(2, "gate"),
            seen(3, "yard"),
            picture(1, false),
            picture(1, false),
            picture(2, false),
            picture(3, false),
        ];
        events.apply(&changes).unwrap();
        // Of two pictures the better one counts.
        let first = events.pictures(100).unwrap().last().unwrap().id;
        understand(&mut events, |p| {
            Some(if p.id == first {
                5
            } else {
                p.event as usize + 6
            })
        });
        assert_eq!(events.pictures_waiting().unwrap(), 0);
        let found = events.find(&ALL, &towards(5)).unwrap();
        assert_eq!(found[0].0.id, 1);
        assert!(found[0].1 > 0.95 && found[1].1 < 0.5);
        assert_eq!(found.len(), 3, "every event only once");
        let yard = Filter {
            cameras: vec!["yard".into()],
            ..ALL
        };
        assert_eq!(ids(&events.find(&yard, &towards(5)).unwrap()), [3]);
        let one = Filter { limit: 1, ..ALL };
        assert_eq!(ids(&events.find(&one, &towards(8)).unwrap()), [2]);
    }

    #[test]
    fn an_object_counts_more_than_its_surroundings() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        let changes = [
            seen(1, "a"),
            seen(2, "a"),
            picture(1, true),
            picture(2, false),
        ];
        events.apply(&changes).unwrap();
        understand(&mut events, |_| Some(4));
        assert_eq!(ids(&events.find(&ALL, &towards(4)).unwrap()), [2, 1]);
    }

    #[test]
    fn the_figure_of_a_person_decides_between_similar_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        let mut changes: Vec<_> = (1..=5).map(|id| seen(id, "gate")).collect();
        changes.extend((1..=5).map(|id| picture(id, false)));
        events.apply(&changes).unwrap();
        // To the model for searching everybody is the same.
        understand(&mut events, |_| Some(5));
        let find = |e: &Events, by: &Examples| ids(&e.alike(&ALL, by).unwrap().unwrap());
        assert_eq!(find(&events, &like(&[1])), [5, 4, 3, 2]);
        events
            .figured(1, &[(1, towards(1)), (2, towards(1))])
            .unwrap();
        events
            .figured(2, &[(1, towards(9)), (2, towards(1))])
            .unwrap();
        // Less alike than two people usually are.
        let other = |direction: usize| {
            let mut vector = vec![0.0_f32; 20];
            vector[direction] = 1.0;
            vector
        };
        events.figured(3, &[(1, other(2))]).unwrap();
        events.figured(5, &[(1, other(3))]).unwrap();
        // The best moment counts, and who was not looked at is neither like nor unlike.
        assert_eq!(find(&events, &like(&[1])), [2, 4, 5, 3]);
        let not = Examples {
            unlike: vec![5],
            ..like(&[1])
        };
        assert_eq!(find(&events, &not), [2, 4, 3]);
        // An example nobody has looked at compares as before.
        assert_eq!(find(&events, &like(&[4])), [5, 3, 2, 1]);
        // The web server may be newer than the analysis, which makes the table.
        events.conn.execute("DROP TABLE figure", []).unwrap();
        assert_eq!(find(&events, &like(&[1])), [5, 4, 3, 2]);
    }

    #[test]
    fn events_with_a_similar_object_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        let mut changes: Vec<_> = (1..=5).map(|id| seen(id, "gate")).collect();
        changes.extend((1..=4).map(|id| picture(id, false)));
        // Everybody at the gate has the gate behind them.
        changes.extend([picture(1, true), picture(3, true)]);
        events.apply(&changes).unwrap();
        understand(&mut events, |p| match (p.event, p.scene) {
            (_, true) => Some(0),
            (1 | 4, false) => Some(5),
            (event, false) => Some(event as usize + 6),
        });
        let found = events.alike(&ALL, &like(&[1])).unwrap().unwrap();
        assert_eq!(found[0].0.id, 4, "it looks the same");
        assert_eq!(found.len(), 3, "without itself");
        assert!(found[0].1 > 0.95 && found[1].1 < 0.5, "{found:?}");
        assert_eq!(
            events.alike(&ALL, &like(&[5])).unwrap(),
            None,
            "nobody has looked yet"
        );
        assert_eq!(events.alike(&ALL, &like(&[99])).unwrap(), None);
    }

    fn like(ids: &[i64]) -> Examples {
        Examples {
            like: ids.to_vec(),
            ..Examples::default()
        }
    }

    #[test]
    fn examples_for_and_against_change_the_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        let mut changes: Vec<_> = (1..=6).map(|id| seen(id, "gate")).collect();
        changes.extend((1..=6).map(|id| picture(id, false)));
        events.apply(&changes).unwrap();
        // A coat (0), a hat (1), a bag (2), and the numbers of nothing else.
        let looks: [&[usize]; 6] = [&[0, 1], &[0, 2], &[1, 2], &[0], &[1], &[2]];
        let pictures = events.pictures(100).unwrap();
        let learned: Vec<_> = pictures
            .into_iter()
            .map(|p| {
                let parts: Vec<_> = looks[p.event as usize - 1]
                    .iter()
                    .map(|d| towards(*d))
                    .collect();
                (p, middle(&parts))
            })
            .collect();
        events.understood(&learned).unwrap();
        let order = |by: &Examples| ids(&events.alike(&ALL, by).unwrap().unwrap());
        // With a coat and a hat: either of them is as good.
        let first = order(&like(&[1]));
        assert_eq!(first.len(), 5);
        assert!(first.iter().position(|id| *id == 6) > Some(3), "{first:?}");
        // Another one with a coat says that it is about the coat.
        assert_eq!(order(&like(&[1, 2]))[0], 4);
        // Not the one with only a hat: again the coat, and neither example is shown.
        let not = Examples {
            unlike: vec![5],
            ..like(&[1])
        };
        assert_eq!(order(&not)[..2], [4, 2]);
        assert!(!order(&not).contains(&5));
        // Something nobody has understood changes nothing.
        let unknown = Examples {
            like: vec![1, 77],
            unlike: vec![78],
            look: None,
        };
        assert_eq!(order(&unknown), first);
        // A picture without an event.
        let drawn = Examples {
            look: Some(towards(2)),
            ..Examples::default()
        };
        assert_eq!(order(&drawn)[0], 6);
        // The same for and against leaves no direction worth following, but an answer.
        let both = Examples {
            unlike: vec![1],
            ..like(&[1])
        };
        assert_eq!(order(&both).len(), 5);
        // Pictures of another model fit nothing.
        let other = Examples {
            look: Some(vec![1.0; 3]),
            ..Examples::default()
        };
        assert!(order(&other).is_empty());
    }

    #[test]
    fn another_model_starts_from_the_thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        assert!(events.use_model("one").unwrap());
        let changes = [
            seen(1, "a"),
            Change::Thumbnail(1, vec![9]),
            picture(1, false),
        ];
        events.apply(&changes).unwrap();
        understand(&mut events, |_| Some(1));
        assert!(!events.use_model("one").unwrap());
        assert_eq!(events.find(&ALL, &towards(1)).unwrap().len(), 1);
        assert!(events.use_model("two").unwrap());
        assert!(events.find(&ALL, &towards(1)).unwrap().is_empty());
        assert_eq!(events.pictures(5).unwrap()[0].jpeg, [9]);
    }

    #[test]
    fn after_a_change_of_the_model_the_newest_events_come_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        for id in 1..=5 {
            let changes = [seen(id, "a"), Change::Thumbnail(id, vec![9])];
            events.apply(&changes).unwrap();
        }
        // This one has been waiting already.
        events.apply(&[picture(4, false)]).unwrap();
        events.use_model("one").unwrap();
        let order = |events: &Events| -> Vec<i64> {
            let pictures = events.pictures(100).unwrap();
            pictures.iter().map(|p| p.event).collect()
        };
        assert_eq!(order(&events), [5, 4, 3, 2, 1]);
        assert_eq!(events.limit_pictures(2).unwrap(), 3);
        assert_eq!(order(&events), [5, 4]);
    }

    #[test]
    fn unreadable_deleted_and_too_many_pictures_go_away() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = open(&dir);
        let mut changes = vec![seen(1, "a"), seen(2, "a")];
        changes.extend((0..6).map(|i| picture(1 + i % 2, false)));
        events.apply(&changes).unwrap();
        assert_eq!(events.limit_pictures(4).unwrap(), 2);
        assert_eq!(events.limit_pictures(4).unwrap(), 0);
        let taken = events.pictures(1).unwrap();
        assert_eq!(events.forget_before(1_500, 10).unwrap(), 1);
        // The three of the newer event were kept, and one of the event that is gone now.
        assert_eq!(events.pictures_waiting().unwrap(), 3);
        // The event disappears while the model works.
        let gone = Picture {
            event: 1,
            ..taken[0].clone()
        };
        events.understood(&[(gone, Some(towards(1)))]).unwrap();
        understand(&mut events, |_| None);
        assert_eq!(events.pictures_waiting().unwrap(), 0);
        events
            .apply(&[picture(2, false), picture(2, true)])
            .unwrap();
        assert_eq!(events.limit_pictures(0).unwrap(), 2, "nobody wants them");
        assert!(events.find(&ALL, &towards(1)).unwrap().is_empty());
    }

    #[test]
    fn a_search_in_a_time_does_not_read_everything() {
        let dir = tempfile::tempdir().unwrap();
        let events = Events::open(&dir.path().join("events.db")).unwrap();
        let plan = |table: &str, filter: &Filter| {
            let (terms, values) = events.terms(filter).unwrap().unwrap();
            let from = with_events(table, filter);
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT {table}.data FROM {from} WHERE {terms} \
                 ORDER BY event.id"
            );
            let mut statement = events.conn.prepare(&sql).unwrap();
            let rows = statement.query_map(params_from_iter(values), |r| r.get::<_, String>(3));
            let rows: Vec<_> = rows.unwrap().map(|r| r.unwrap()).collect();
            rows.join("; ")
        };
        let today = Filter {
            from_ms: Some(1000),
            ..Filter::default()
        };
        let evenings = Filter {
            periods: vec![(1000, 2000), (3000, 4000)],
            ..Filter::default()
        };
        for table in ["vector", "figure"] {
            for filter in [&today, &evenings] {
                let plan = plan(table, filter);
                assert!(!plan.contains(&format!("SCAN {table}")), "{plan}");
                // Sorting would carry all the numbers around.
                assert!(!plan.contains("TEMP B-TREE"), "{plan}");
            }
        }
    }
}
