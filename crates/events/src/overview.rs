//! Many events at a glance.

use config::Object;
use rusqlite::params_from_iter;
use serde::Serialize;

use crate::{Error, Events, Filter, Result};

/// Events that follow each other closely.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mark {
    pub from_ms: i64,
    pub to_ms: i64,
    pub count: u32,
    /// Each once, in the order of appearance.
    pub objects: Vec<Object>,
    /// Whether at least one of the events is not doubted by the language model.
    pub sure: bool,
}

pub(crate) fn object(name: &str) -> Result<Object> {
    Object::from_name(name)
        .ok_or_else(|| Error::InvalidParameterName(format!("unknown object {name:?}")))
}

impl Events {
    /// All events of the filter, joined where less than `join_ms` is between them.
    /// However many there are, no more marks than fit next to each other.
    pub fn marks(&self, filter: &Filter, join_ms: i64) -> Result<Vec<Mark>> {
        let Some((terms, values)) = self.terms(filter)? else {
            return Ok(Vec::new());
        };
        let doubtful = if self.has("description")? {
            "EXISTS (SELECT 1 FROM description d WHERE d.event = event.id AND NOT d.confirmed)"
        } else {
            "0"
        };
        let sql = format!(
            "SELECT start_ms, last_ms, object, {doubtful} FROM event WHERE {terms} \
             ORDER BY start_ms, id"
        );
        let mut statement = self.conn.prepare_cached(&sql)?;
        let mut rows = statement.query(params_from_iter(values))?;
        let mut marks: Vec<Mark> = Vec::new();
        while let Some(row) = rows.next()? {
            let (from_ms, to_ms): (i64, i64) = (row.get(0)?, row.get(1)?);
            let kind = object(row.get_ref(2)?.as_str()?)?;
            let sure = !row.get::<_, bool>(3)?;
            match marks.last_mut() {
                Some(last) if from_ms <= last.to_ms.saturating_add(join_ms) => {
                    last.to_ms = last.to_ms.max(to_ms);
                    last.count += 1;
                    last.sure |= sure;
                    if !last.objects.contains(&kind) {
                        last.objects.push(kind);
                    }
                }
                _ => marks.push(Mark {
                    from_ms,
                    to_ms,
                    count: 1,
                    objects: vec![kind],
                    sure,
                }),
            }
        }
        Ok(marks)
    }

    /// How many events began in each part of the time, by camera. Parts are
    /// `step_ms` long and counted from `from_ms`; empty ones are left out.
    pub fn activity(
        &self,
        filter: &Filter,
        from_ms: i64,
        step_ms: i64,
    ) -> Result<Vec<(String, i64, u32)>> {
        let Some((terms, mut values)) = self.terms(filter)? else {
            return Ok(Vec::new());
        };
        // An event counts once, where it began.
        values.extend([from_ms, from_ms, step_ms.max(1)].map(Into::into));
        let sql = format!(
            "SELECT camera, start_ms, count(*) FROM \
             (SELECT camera, start_ms FROM event WHERE {terms} AND start_ms >= ?) \
             GROUP BY camera, (start_ms - ?) / ? ORDER BY camera, start_ms"
        );
        let read = |row: &rusqlite::Row<'_>| {
            let start: i64 = row.get(1)?;
            let part = (start - from_ms) / step_ms.max(1);
            Ok((row.get(0)?, part, row.get(2)?))
        };
        self.conn
            .prepare_cached(&sql)?
            .query_map(params_from_iter(values), read)?
            .collect()
    }

    /// What is in front of the cameras: events that have not ended.
    pub fn present(&self) -> Result<Vec<(String, Object)>> {
        let sql = "SELECT DISTINCT camera, object FROM event WHERE end_ms IS NULL";
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut rows = statement.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            found.push((row.get(0)?, object(row.get_ref(1)?.as_str()?)?));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Area, Change, Description, Event};

    /// Camera, object, start and end in seconds.
    fn open(list: &[(&str, Object, i64, Option<i64>)]) -> (tempfile::TempDir, Events) {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        for (id, (camera, object, start, end)) in (1..).zip(list) {
            let event = Event {
                id,
                camera: (*camera).into(),
                object: *object,
                start_ms: start * 1000,
                last_ms: end.unwrap_or(*start) * 1000,
                end_ms: end.map(|e| e * 1000),
                score: 0.8,
                best_ms: start * 1000,
                area: Area::default(),
                zones: vec![],
                speed: None,
                description: None,
                recognised: crate::Recognised::default(),
            };
            events.apply(&[Change::Event(event)]).unwrap();
        }
        (dir, events)
    }

    #[test]
    fn close_events_become_one_mark() {
        use Object::{Dog, Person};
        let (_dir, mut events) = open(&[
            ("a", Person, 10, Some(20)),
            ("a", Dog, 12, Some(14)),
            ("a", Person, 23, Some(25)),
            ("b", Person, 26, Some(27)),
            ("a", Person, 40, None),
        ]);
        let filter = Filter {
            cameras: vec!["a".into()],
            ..Filter::default()
        };
        let no = Description {
            text: "A bag.".into(),
            confirmed: false,
        };
        events.described(2, Some(&no), None).unwrap();
        events.described(5, Some(&no), None).unwrap();
        let marks = events.marks(&filter, 3000).unwrap();
        let first = Mark {
            from_ms: 10_000,
            to_ms: 25_000,
            count: 3,
            objects: vec![Person, Dog],
            sure: true,
        };
        assert_eq!(marks[0], first);
        assert_eq!((marks.len(), marks[1].count, marks[1].sure), (2, 1, false));
        assert_eq!(events.marks(&filter, 2999).unwrap().len(), 3);
        let present = events.present().unwrap();
        assert_eq!(present, [("a".to_owned(), Person)]);
    }

    #[test]
    fn events_are_counted_where_they_began() {
        use Object::Person;
        let (_dir, events) = open(&[
            ("a", Person, 95, Some(130)),
            ("a", Person, 100, Some(190)),
            ("a", Person, 159, Some(161)),
            ("a", Person, 160, Some(161)),
            ("b", Person, 219, None),
            ("b", Person, 220, None),
        ]);
        let filter = Filter {
            from_ms: Some(100_000),
            to_ms: Some(220_000),
            ..Filter::default()
        };
        let found = events.activity(&filter, 100_000, 60_000).unwrap();
        let expected = [("a", 0, 2), ("a", 1, 1), ("b", 1, 1)];
        assert_eq!(found, expected.map(|(c, p, n)| (c.to_owned(), p, n)));
    }
}
