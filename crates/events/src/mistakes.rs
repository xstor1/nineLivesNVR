//! What the detection takes for something else again and again at the same place.
//!
//! A blanket that looks like a car looks like one every evening. The language model
//! doubts each of these events, but it cannot tell the detection.

use std::collections::BTreeMap;

use config::{Object, Polygon};
use rusqlite::Row;
use serde::Serialize;

use crate::{Area, Events, Result, area};

/// Fewer could be chance.
const OFTEN: usize = 5;
/// Areas that overlap so much show the same thing.
const SAME: f32 = 0.5;
/// The newest are enough, and each is compared with each other one.
const MOST: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mistake {
    pub camera: String,
    /// What it was taken for most often.
    pub object: Object,
    /// What should not be looked for there any more.
    pub objects: Vec<Object>,
    pub count: usize,
    pub first_ms: i64,
    pub last_ms: i64,
    /// The one in the middle of them, to show its picture.
    pub event: i64,
    /// Where these things touch the ground.
    pub area: Polygon,
}

struct Judged {
    id: i64,
    camera: String,
    object: Object,
    start_ms: i64,
    area: Area,
    confirmed: bool,
}

fn judged(row: &Row<'_>) -> rusqlite::Result<Option<Judged>> {
    let object: String = row.get(2)?;
    let Some(object) = Object::from_name(&object) else {
        return Ok(None);
    };
    Ok(Some(Judged {
        id: row.get(0)?,
        camera: row.get(1)?,
        object,
        start_ms: row.get(3)?,
        confirmed: row.get(4)?,
        area: area(row, 5)?,
    }))
}

/// What the model gives another name from one picture to the next.
fn together(object: Object) -> Vec<Object> {
    match object {
        Object::Car | Object::Truck | Object::Bus => vec![Object::Car, Object::Truck, Object::Bus],
        other => vec![other],
    }
}

fn overlap(a: &Area, b: &Area) -> f32 {
    let side = |a: f32, aw: f32, b: f32, bw: f32| ((a + aw).min(b + bw) - a.max(b)).max(0.0);
    let both = side(a.x, a.w, b.x, b.w) * side(a.y, a.h, b.y, b.h);
    let all = a.w * a.h + b.w * b.h - both;
    if all > 0.0 { both / all } else { 0.0 }
}

/// The detection goes by the same point.
fn foot(a: &Area) -> (f32, f32) {
    (a.x + a.w / 2.0, (a.y + a.h).min(0.999))
}

/// Around where they stand, with some room because no two pictures are the same.
fn ground(areas: &[&Area]) -> Polygon {
    let mut edges = [1.0_f32, 1.0, 0.0, 0.0];
    for a in areas {
        let (x, y) = foot(a);
        let (wide, high) = ((a.w / 4.0).max(0.01), (a.h / 6.0).max(0.01));
        edges = [
            edges[0].min(x - wide),
            edges[1].min(y - high),
            edges[2].max(x + wide),
            edges[3].max(y + high),
        ];
    }
    let [left, top, right, bottom] = edges.map(|e| (e.clamp(0.0, 1.0) * 1000.0).round() / 1000.0);
    Polygon(vec![
        [left, top],
        [right, top],
        [right, bottom],
        [left, bottom],
    ])
}

/// All of one camera, the newest first.
fn find(all: &[Judged], result: &mut Vec<Mistake>) {
    let mut kinds: BTreeMap<Vec<Object>, Vec<&Judged>> = BTreeMap::new();
    for e in all.iter().filter(|e| !e.confirmed) {
        // Leaving out people is nothing to suggest: a burglar could stand there.
        if e.object != Object::Person {
            kinds.entry(together(e.object)).or_default().push(e);
        }
    }
    for (objects, mut left) in kinds {
        left.truncate(MOST);
        loop {
            let like = |e: &Judged| {
                let same = left.iter().filter(|o| overlap(&e.area, &o.area) >= SAME);
                same.copied().collect::<Vec<_>>()
            };
            let Some((middle, same)) = left
                .iter()
                .map(|e| (*e, like(e)))
                .max_by_key(|(_, same)| same.len())
                .filter(|(_, same)| same.len() >= OFTEN)
            else {
                break;
            };
            let area = ground(&same.iter().map(|e| &e.area).collect::<Vec<_>>());
            // A real one was there, too, and has to be found the next time.
            let real = all.iter().any(|e| {
                let (x, y) = foot(&e.area);
                e.confirmed && objects.contains(&e.object) && area.contains(x, y)
            });
            if !real {
                let count = |o: &Object| same.iter().filter(|e| e.object == *o).count();
                result.push(Mistake {
                    camera: middle.camera.clone(),
                    object: *objects
                        .iter()
                        .max_by_key(|o| count(o))
                        .unwrap_or(&middle.object),
                    objects: objects.clone(),
                    count: same.len(),
                    first_ms: same.iter().map(|e| e.start_ms).min().unwrap_or_default(),
                    last_ms: same.iter().map(|e| e.start_ms).max().unwrap_or_default(),
                    event: middle.id,
                    area,
                });
            }
            let gone: Vec<i64> = same.iter().map(|e| e.id).collect();
            left.retain(|e| !gone.contains(&e.id));
        }
    }
}

impl Events {
    /// Places where something was doubted again and again since then and never
    /// confirmed. The most frequent first.
    pub fn mistakes(&self, since_ms: i64) -> Result<Vec<Mistake>> {
        let mut result = Vec::new();
        if !self.has("description")? {
            return Ok(result);
        }
        let mut cameras: BTreeMap<String, Vec<Judged>> = BTreeMap::new();
        let sql = "SELECT id, camera, object, start_ms, confirmed, x, y, w, h FROM event \
                   JOIN description ON description.event = event.id \
                   WHERE start_ms >= ? ORDER BY start_ms DESC";
        let mut statement = self.conn.prepare_cached(sql)?;
        for event in statement.query_map([since_ms], judged)? {
            if let Some(event) = event? {
                cameras.entry(event.camera.clone()).or_default().push(event);
            }
        }
        for all in cameras.values() {
            find(all, &mut result);
        }
        result.sort_by_key(|m| std::cmp::Reverse(m.count));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(id: i64, object: Object, x: f32, confirmed: bool) -> Judged {
        let area = Area {
            x,
            y: 0.5,
            w: 0.2,
            h: 0.3,
        };
        Judged {
            id,
            camera: "bedroom".into(),
            object,
            start_ms: id * 1000,
            area,
            confirmed,
        }
    }

    fn found(all: &[Judged]) -> Vec<Mistake> {
        let mut result = Vec::new();
        find(all, &mut result);
        result
    }

    #[test]
    fn a_blanket_that_is_always_a_car_is_noticed() {
        let kinds = [Object::Car, Object::Truck, Object::Car, Object::Car];
        let blanket = |n: i64| {
            let object = kinds[usize::try_from(n).unwrap() % 4];
            seen(n, object, 0.1 + n as f32 * 0.002, false)
        };
        let mut all: Vec<_> = (0..4).map(blanket).collect();
        // Elsewhere, and somebody who sleeps there every night.
        all.push(seen(50, Object::Car, 0.7, false));
        all.extend((60..70).map(|n| seen(n, Object::Person, 0.1, false)));
        all.push(seen(80, Object::Person, 0.1, true));
        assert_eq!(found(&all), []);

        all.extend((4..6).map(blanket));
        let found = found(&all);
        assert_eq!(found.len(), 1);
        let m = &found[0];
        assert_eq!((m.object, m.count), (Object::Car, 6));
        assert_eq!(m.objects, [Object::Car, Object::Truck, Object::Bus]);
        assert_eq!((m.first_ms, m.last_ms), (0, 5000));
        assert!(m.event < 6);
        for e in all.iter().filter(|e| e.id < 6) {
            let (x, y) = foot(&e.area);
            assert!(m.area.contains(x, y));
        }
        let (x, y) = foot(&all[4].area);
        assert!(!m.area.contains(x, y));
    }

    #[test]
    fn where_a_real_one_was_nothing_is_suggested() {
        let mut all: Vec<_> = (0..9).map(|n| seen(n, Object::Cat, 0.1, false)).collect();
        assert_eq!(found(&all).len(), 1);
        // Another kind says nothing about cats.
        all.push(seen(20, Object::Dog, 0.1, true));
        assert_eq!(found(&all).len(), 1);
        all.push(seen(21, Object::Cat, 0.12, true));
        assert_eq!(found(&all), []);
    }
}
