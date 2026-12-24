//! Decides which pictures are worth looking at with the model.

use config::Polygon;
use events::{Area, Places};
use gpu::{CELL, Motion};

/// Blocks of a cell (of 16) that have to change.
const CHANGED: u8 = 4;
/// Cells next to each other that have to change. One alone is mostly noise.
const NEIGHBOURS: usize = 2;
/// If more of the picture changes at once, it was the light.
const LIGHT: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Quiet,
    Motion,
    /// A lamp, the sun, or the camera switched between day and night.
    Light,
}

/// Judges the cells measured on the graphics card.
pub struct Gate {
    /// Size of the picture in cells, with a last one that may be cut off.
    size: (f32, f32),
    columns: usize,
    /// Cells that are not covered by a mask.
    watched: Vec<bool>,
}

impl Gate {
    pub fn new(width: usize, height: usize, masks: &[Polygon]) -> Self {
        let (columns, rows) = Motion::grid(width, height);
        let watched = (0..columns * rows)
            .map(|i| {
                let centre = |n: usize, length: usize| {
                    ((n * CELL + CELL / 2) as f32 / length as f32).min(1.0)
                };
                let (x, y) = (centre(i % columns, width), centre(i / columns, height));
                !masks.iter().any(|m| m.contains(x, y))
            })
            .collect();
        let size = (width as f32 / CELL as f32, height as f32 / CELL as f32);
        Self {
            size,
            columns,
            watched,
        }
    }

    fn changed(&self, cells: &[u8]) -> Vec<bool> {
        let cells = cells.iter().zip(&self.watched);
        cells
            .map(|(c, watched)| *watched && *c >= CHANGED)
            .collect()
    }

    /// Where something moves, without cells that are alone.
    pub fn places(&self, cells: &[u8]) -> Places {
        let changed = self.changed(cells);
        let mut places = Places::default();
        for i in (0..changed.len()).filter(|i| changed[*i]) {
            let (x, y) = (i % self.columns, i / self.columns);
            let rows = y.saturating_sub(1)..=y + 1;
            let near = rows.flat_map(|y| {
                (x.saturating_sub(1)..(x + 2).min(self.columns)).map(move |x| (x, y))
            });
            let together = near
                .filter(|(x, y)| changed.get(y * self.columns + x) == Some(&true))
                .count();
            if together >= NEIGHBOURS {
                let (width, height) = self.size;
                places.add(&Area {
                    x: x as f32 / width,
                    y: y as f32 / height,
                    w: 1.0 / width,
                    h: 1.0 / height,
                });
            }
        }
        places
    }

    pub fn judge(&self, cells: &[u8]) -> Verdict {
        let changed = self.changed(cells);
        let count = changed.iter().filter(|c| **c).count();
        let watched = self.watched.iter().filter(|w| **w).count();
        if count as f32 > LIGHT * watched as f32 {
            return Verdict::Light;
        }
        let at = |x: usize, y: usize| {
            x < self.columns && changed.get(y * self.columns + x).copied().unwrap_or(false)
        };
        let together = (0..changed.len()).filter(|i| changed[*i]).any(|i| {
            let (x, y) = (i % self.columns, i / self.columns);
            let near = [
                (x + 1, y),
                (x, y + 1),
                (x + 1, y + 1),
                (x.wrapping_sub(1), y + 1),
            ];
            near.iter().filter(|(x, y)| at(*x, *y)).count() + 1 >= NEIGHBOURS
        });
        if together {
            Verdict::Motion
        } else {
            Verdict::Quiet
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(changed: &[(usize, usize)]) -> Vec<u8> {
        let mut cells = vec![0; 40 * 30];
        for (x, y) in changed {
            cells[y * 40 + x] = 16;
        }
        cells
    }

    #[test]
    fn single_cells_are_noise() {
        let gate = Gate::new(640, 480, &[]);
        assert_eq!(gate.judge(&cells(&[])), Verdict::Quiet);
        assert_eq!(
            gate.judge(&cells(&[(3, 3), (20, 3), (3, 20)])),
            Verdict::Quiet
        );
        // The end of one row is not next to the start of the following one.
        assert_eq!(gate.judge(&cells(&[(39, 3), (0, 4)])), Verdict::Quiet);
        for next in [(4, 3), (3, 4), (4, 4), (2, 4)] {
            assert_eq!(
                gate.judge(&cells(&[(3, 3), next])),
                Verdict::Motion,
                "{next:?}"
            );
        }
        let mut weak = cells(&[(3, 3), (3, 4)]);
        weak.iter_mut().for_each(|c| *c /= 5);
        assert_eq!(gate.judge(&weak), Verdict::Quiet);
    }

    #[test]
    fn masks_hide_motion() {
        let left = Polygon(vec![[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]]);
        let gate = Gate::new(640, 480, &[left]);
        assert_eq!(gate.judge(&cells(&[(3, 3), (3, 4)])), Verdict::Quiet);
        assert_eq!(gate.judge(&cells(&[(30, 3), (30, 4)])), Verdict::Motion);
        // Only the visible half counts for a change of light.
        let right: Vec<_> = (0..40 * 21).map(|i| (i % 40, i / 40)).collect();
        assert_eq!(gate.judge(&cells(&right)), Verdict::Light);
    }

    #[test]
    fn places_are_those_of_the_picture() {
        let of = |areas: &[(f32, f32, f32, f32)]| {
            let mut places = Places::default();
            for (x, y, w, h) in areas.iter().copied() {
                places.add(&Area { x, y, w, h });
            }
            places
        };
        let gate = Gate::new(640, 480, &[]);
        // One alone is noise, also beside something that moves.
        let seen = cells(&[(20, 15), (21, 15), (0, 0), (39, 7), (0, 8)]);
        assert_eq!(gate.places(&seen), of(&[(0.5, 0.5, 0.05, 1.0 / 30.0)]));
        assert!(gate.places(&cells(&[])).is_empty());
        let left = Polygon(vec![[0.0, 0.0], [0.9, 0.0], [0.9, 1.0], [0.0, 1.0]]);
        let gate = Gate::new(640, 480, &[left]);
        assert!(gate.places(&seen).is_empty(), "masked");
    }

    #[test]
    fn everything_at_once_is_light() {
        let gate = Gate::new(640, 480, &[]);
        assert_eq!(gate.judge(&[16; 1200]), Verdict::Light);
    }

    #[test]
    fn a_fully_masked_picture_is_quiet() {
        let all = Polygon(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        assert_eq!(
            Gate::new(640, 480, &[all]).judge(&[16; 1200]),
            Verdict::Quiet
        );
    }
}
