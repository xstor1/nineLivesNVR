//! Where in the picture something moved, to search a part of it later.
//!
//! The analysis compares every picture with the background anyway. Of ten seconds
//! only the places are kept, on a grid that is the same for all cameras.

use index::Result;
use rusqlite::{OptionalExtension, params};

use crate::{Area, Events};

pub const COLUMNS: usize = 32;
pub const ROWS: usize = 18;
/// One row stands for this time after its beginning.
pub const PART_MS: i64 = 10_000;
/// Bytes of a grid with a bit for each place.
const DENSE: usize = COLUMNS * ROWS / 8;

/// Places of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Places([u64; COLUMNS * ROWS / 64]);

/// Which steps of the grid a part of the length of the picture covers: those with
/// their middle in it, or at least the one it is in.
fn steps(from: f32, to: f32, count: usize) -> std::ops::Range<usize> {
    let step = |at: f32| ((at.clamp(0.0, 1.0) * count as f32 - 0.5).ceil() as usize).min(count);
    let (first, end) = (step(from), step(to));
    if first < end {
        return first..end;
    }
    let middle = (f32::midpoint(from, to).clamp(0.0, 1.0) * count as f32) as usize;
    let middle = middle.min(count - 1);
    middle..middle + 1
}

impl Places {
    pub fn add(&mut self, area: &Area) {
        for y in steps(area.y, area.y + area.h, ROWS) {
            for x in steps(area.x, area.x + area.w, COLUMNS) {
                self.set(y * COLUMNS + x);
            }
        }
    }

    fn set(&mut self, place: usize) {
        if let Some(part) = self.0.get_mut(place / 64) {
            *part |= 1 << (place % 64);
        }
    }

    pub fn join(&mut self, other: &Self) {
        self.0.iter_mut().zip(other.0).for_each(|(a, b)| *a |= b);
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|part| *part == 0)
    }

    fn touches(&self, other: &Self) -> bool {
        self.0.iter().zip(other.0).any(|(a, b)| a & b != 0)
    }

    /// The numbers of the places if there are few, otherwise the whole grid. The
    /// length tells which.
    fn pack(&self) -> Vec<u8> {
        let count: u32 = self.0.iter().map(|part| part.count_ones()).sum();
        if count as usize * 2 >= DENSE {
            return self.0.iter().flat_map(|part| part.to_le_bytes()).collect();
        }
        let places = (0..COLUMNS * ROWS).filter(|i| self.0[i / 64] >> (i % 64) & 1 == 1);
        places.flat_map(|i| (i as u16).to_le_bytes()).collect()
    }

    fn unpack(stored: &[u8]) -> Self {
        let mut places = Self::default();
        if stored.len() == DENSE {
            let (parts, _) = stored.as_chunks::<8>();
            for (part, bytes) in places.0.iter_mut().zip(parts) {
                *part = u64::from_le_bytes(*bytes);
            }
        } else {
            for bytes in stored.as_chunks::<2>().0 {
                places.set(usize::from(u16::from_le_bytes(*bytes)));
            }
        }
        places
    }
}

/// What moved in ten seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Movement {
    pub camera: String,
    /// When it began.
    pub time_ms: i64,
    pub places: Places,
}

impl Movement {
    pub(crate) fn save(&self, conn: &rusqlite::Connection) -> Result<()> {
        conn.prepare_cached(
            "INSERT INTO movement (camera, time_ms, places) VALUES (?, ?, ?) \
             ON CONFLICT DO UPDATE SET places = excluded.places",
        )?
        .execute(params![self.camera, self.time_ms, self.places.pack()])?;
        Ok(())
    }
}

impl Events {
    /// When something moved in this part of the picture, oldest first. Times that
    /// follow each other closely are one.
    pub fn moved_in(
        &self,
        camera: &str,
        area: &Area,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<(i64, i64)>> {
        if !self.has("movement")? {
            return Ok(Vec::new());
        }
        let mut wanted = Places::default();
        wanted.add(area);
        let sql = "SELECT time_ms, places FROM movement \
                   WHERE camera = ? AND time_ms > ? AND time_ms < ? ORDER BY time_ms";
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut rows = statement.query(params![camera, from_ms - PART_MS, to_ms])?;
        let mut times: Vec<(i64, i64)> = Vec::new();
        while let Some(row) = rows.next()? {
            if !Places::unpack(row.get_ref(1)?.as_blob()?).touches(&wanted) {
                continue;
            }
            let start: i64 = row.get(0)?;
            let end = start + PART_MS;
            match times.last_mut() {
                Some(last) if start - last.1 <= PART_MS => last.1 = end,
                _ => times.push((start, end)),
            }
        }
        Ok(times)
    }

    /// Since when it is known where something moved.
    pub fn moved_since(&self, camera: &str) -> Result<Option<i64>> {
        if !self.has("movement")? {
            return Ok(None);
        }
        let sql = "SELECT time_ms FROM movement WHERE camera = ? ORDER BY time_ms LIMIT 1";
        let mut statement = self.conn.prepare_cached(sql)?;
        statement.query_row([camera], |row| row.get(0)).optional()
    }

    pub(crate) fn forget_movement_before(&self, time_ms: i64) -> Result<usize> {
        // Camera by camera, because only so the index helps. This runs every minute.
        let next = "SELECT min(camera) FROM movement WHERE camera > ?";
        let mut camera = String::new();
        let mut deleted = 0;
        loop {
            let found: Option<String> = self
                .conn
                .prepare_cached(next)?
                .query_row([&camera], |row| row.get(0))?;
            let Some(found) = found else {
                return Ok(deleted);
            };
            camera = found;
            deleted += self
                .conn
                .prepare_cached("DELETE FROM movement WHERE camera = ? AND time_ms < ?")?
                .execute(params![camera, time_ms])?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;

    fn area(x: f32, y: f32, w: f32, h: f32) -> Area {
        Area { x, y, w, h }
    }
    fn places(areas: &[Area]) -> Places {
        let mut places = Places::default();
        areas.iter().for_each(|a| places.add(a));
        places
    }
    fn count(p: &Places) -> u32 {
        p.0.iter().map(|part| part.count_ones()).sum()
    }

    #[test]
    fn every_grid_fills_this_one_without_holes() {
        // Small streams have fewer cells than there are places, large ones more.
        for (columns, rows) in [(22, 18), (40, 30), (44, 36), (80, 45)] {
            let (w, h) = (1.0 / columns as f32, 1.0 / rows as f32);
            let all: Vec<_> = (0..columns * rows)
                .map(|i| area((i % columns) as f32 * w, (i / columns) as f32 * h, w, h))
                .collect();
            assert_eq!(count(&places(&all)), 576, "{columns} x {rows}");
            assert!(count(&places(&all[..1])) <= 4);
        }
        assert_eq!(count(&places(&[area(0.99, 0.99, 0.5, 0.5)])), 1);
        assert_eq!(count(&places(&[area(0.5, 0.5, 0.0, 0.0)])), 1);
    }

    #[test]
    fn stored_places_are_the_same() {
        for some in [
            places(&[]),
            places(&[area(0.0, 0.0, 0.1, 0.1), area(0.9, 0.9, 0.1, 0.1)]),
            places(&[area(0.0, 0.0, 1.0, 0.5)]),
            places(&[area(0.0, 0.0, 1.0, 1.0)]),
        ] {
            let stored = some.pack();
            assert!(stored.len() <= DENSE);
            assert_eq!(Places::unpack(&stored), some);
        }
        assert!(places(&[area(0.0, 0.0, 0.1, 0.1)]).pack().len() < 20);
        // Damage must not end anything.
        Places::unpack(&[255; 7]);
    }

    #[test]
    fn motion_is_found_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Events::open(&dir.path().join("events.db")).unwrap();
        let door = area(0.0, 0.0, 0.2, 0.5);
        let tree = area(0.7, 0.1, 0.2, 0.2);
        let moved = |camera: &str, time_ms, areas: &[Area]| {
            Change::Movement(Movement {
                camera: camera.into(),
                time_ms,
                places: places(areas),
            })
        };
        events
            .apply(&[
                moved("gate", 100_000, &[tree]),
                moved("gate", 112_000, &[tree, door]),
                moved("gate", 130_000, &[door]),
                moved("gate", 200_000, &[door]),
                moved("yard", 100_000, &[door]),
            ])
            .unwrap();
        // The last one was not complete yet.
        events
            .apply(&[moved("gate", 200_000, &[door, tree])])
            .unwrap();
        let find = |area: &Area| events.moved_in("gate", area, 0, 900_000).unwrap();
        assert_eq!(find(&door), [(112_000, 140_000), (200_000, 210_000)]);
        assert_eq!(find(&tree), [(100_000, 122_000), (200_000, 210_000)]);
        assert_eq!(find(&area(0.4, 0.8, 0.1, 0.1)), []);
        let later = events.moved_in("gate", &door, 135_000, 200_000).unwrap();
        assert_eq!(later, [(130_000, 140_000)]);
        assert_eq!(events.moved_since("gate").unwrap(), Some(100_000));

        events.forget_spans_before(150_000).unwrap();
        assert_eq!(events.moved_since("gate").unwrap(), Some(200_000));
        assert_eq!(events.moved_since("yard").unwrap(), None);
    }
}
