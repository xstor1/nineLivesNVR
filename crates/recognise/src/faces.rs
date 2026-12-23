//! Finds a face and turns it into numbers that are alike for the same person.

use std::path::Path;

use anyhow::{Result, ensure};
use gpu::{PlainModel, Runtime};

use crate::photo::{Photo, planes};
use crate::{Facts, load};

/// From here on two faces belong to the same person. Not one of 1500 pairs of
/// strangers reached it, whatever the size of the face.
pub const ALIKE: f32 = 0.4;
/// Height in pixels. Of lower ones a third of the people is not recognised.
pub const LEAST_FACE: f32 = 30.0;
const LEAST_SCORE: f32 = 0.7;
/// One number for every so many pixels.
const STEPS: [usize; 3] = [8, 16, 32];
/// Where eyes, nose and corners of the mouth have to be for the second model,
/// in a picture of 112 pixels.
const PLACES: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];
/// Space around a face on the picture for people, relative to its height.
const MARGIN: f32 = 0.45;
const LONGEST: usize = 240;

#[derive(Clone)]
pub struct Face {
    pub score: f32,
    /// Left, top, width and height in pixels.
    pub area: [f32; 4],
    marks: [[f32; 2]; 5],
    /// Of length 1, see [`likeness`].
    pub vector: Vec<f32>,
    /// For people to look at.
    pub picture: Photo,
}

pub struct Faces {
    finder: PlainModel,
    expert: PlainModel,
    find: Facts,
    know: Facts,
}

/// From -1 to 1.
pub fn likeness(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return -1.0;
    }
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

struct Spot {
    score: f32,
    area: [f32; 4],
    marks: [[f32; 2]; 5],
}

/// The best face. `found` are chances, objects, boxes and marks, three of each.
fn best(found: &[Vec<f32>], width: usize) -> Option<Spot> {
    let mut best: Option<Spot> = None;
    for (level, step) in STEPS.into_iter().enumerate() {
        let list = |kind: usize| found.get(3 * kind + level);
        let (chances, objects) = (list(0)?, list(1)?);
        let (boxes, marks) = (list(2)?.as_chunks::<4>().0, list(3)?.as_chunks::<10>().0);
        let columns = width / step;
        let step = step as f32;
        for (place, (chance, object)) in chances.iter().zip(objects).enumerate() {
            let score = (chance.clamp(0.0, 1.0) * object.clamp(0.0, 1.0)).sqrt();
            if score < LEAST_SCORE {
                continue;
            }
            let (Some([x, y, w, h]), Some(marks)) = (boxes.get(place), marks.get(place)) else {
                continue;
            };
            let (column, row) = ((place % columns) as f32, (place / columns) as f32);
            let (w, h) = (w.exp() * step, h.exp() * step);
            // The same face is found in several places. Of several faces the largest is
            // the one of the person the picture is about.
            let weight = |score: f32, height: f32| score * height.sqrt();
            if best
                .as_ref()
                .is_some_and(|b| weight(b.score, b.area[3]) >= weight(score, h))
            {
                continue;
            }
            let (x, y) = ((column + x) * step, (row + y) * step);
            let mut places = [[0.0; 2]; 5];
            for (place, [x, y]) in places.iter_mut().zip(marks.as_chunks::<2>().0) {
                *place = [(column + x) * step, (row + y) * step];
            }
            best = Some(Spot {
                score,
                area: [x - w / 2.0, y - h / 2.0, w, h],
                marks: places,
            });
        }
    }
    best
}

/// Turning, size and shift that bring [`PLACES`] closest to the marks.
fn upright(marks: &[[f32; 2]; 5]) -> [f32; 6] {
    let middle = |points: &[[f32; 2]; 5]| {
        let sum = points
            .iter()
            .fold([0.0; 2], |s, p| [s[0] + p[0], s[1] + p[1]]);
        sum.map(|s| s / 5.0)
    };
    let (from, to) = (middle(&PLACES), middle(marks));
    let (mut along, mut across, mut size) = (0.0, 0.0, 0.0);
    for (p, m) in PLACES.iter().zip(marks) {
        let (px, py) = (p[0] - from[0], p[1] - from[1]);
        let (mx, my) = (m[0] - to[0], m[1] - to[1]);
        along += px * mx + py * my;
        across += px * my - py * mx;
        size += px * px + py * py;
    }
    let (a, b) = (along / size, across / size);
    [
        a,
        -b,
        to[0] - a * from[0] + b * from[1],
        b,
        a,
        to[1] - b * from[0] - a * from[1],
    ]
}

impl Faces {
    pub fn open(runtime: &Runtime, folder: &Path) -> Result<Self> {
        let (finder, find) = load(runtime, folder, "face")?;
        let (expert, know) = load(runtime, folder, "person")?;
        ensure!(
            (find.input[3] as usize).is_multiple_of(STEPS[2]),
            "the model for faces takes another size"
        );
        Ok(Self {
            finder,
            expert,
            find,
            know,
        })
    }

    /// The face of the person on the picture, if it is at least so many pixels high.
    pub fn look(&mut self, photo: &Photo, least: f32) -> Result<Option<Face>> {
        let (height, width) = (self.find.input[2] as usize, self.find.input[3] as usize);
        // Nothing is enlarged: that adds no detail and costs small faces.
        let scale = (photo.width as f32 / width as f32)
            .max(photo.height as f32 / height as f32)
            .max(1.0);
        let all = [0.0, 0.0, width as f32 * scale, height as f32 * scale];
        // This model has learned blue first.
        let picture = planes(&photo.part(all, width, height), [2, 1, 0]);
        let found = self.finder.run_all(&self.find.input, picture)?;
        ensure!(
            found.len() == 12,
            "the model for faces gives {} results",
            found.len()
        );
        let Some(spot) = best(&found, width) else {
            return Ok(None);
        };
        let area = spot.area.map(|v| v * scale);
        if area[3] < least {
            return Ok(None);
        }
        let marks = spot.marks.map(|m| m.map(|v| v * scale));
        let (height, width) = (self.know.input[2] as usize, self.know.input[3] as usize);
        let face = photo.turned(upright(&marks), width, height);
        let mut vector = self
            .expert
            .run(&self.know.input, planes(&face, [0, 1, 2]))?;
        let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        ensure!(length > 0.0, "the model gives nothing for a face");
        vector.iter_mut().for_each(|v| *v /= length);

        let side = area[3] * (1.0 + 2.0 * MARGIN);
        let start = |start: f32, size: f32, whole: usize| {
            (start + size / 2.0 - side / 2.0).clamp(0.0, (whole as f32 - side).max(0.0))
        };
        let around = [
            start(area[0], area[2], photo.width),
            start(area[1], area[3], photo.height),
            side.min(photo.width as f32),
            side.min(photo.height as f32),
        ];
        Ok(Some(Face {
            score: spot.score,
            area,
            marks,
            vector,
            picture: photo.cut(around, LONGEST),
        }))
    }
}

impl Face {
    /// How well a person can be recognised from it, for choosing the best one.
    /// A face seen from the side has the nose beside the eyes.
    pub fn quality(&self) -> f32 {
        let [a, b, nose, ..] = self.marks;
        let eyes = (b[0] - a[0]).hypot(b[1] - a[1]).max(1.0);
        let along = ((nose[0] - a[0]) * (b[0] - a[0]) + (nose[1] - a[1]) * (b[1] - a[1])) / eyes;
        let aside = (along / eyes - 0.5).abs().min(0.5);
        self.score * (1.0 - aside) * (self.area[3] / 100.0).min(1.0).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_face_is_found_at_the_right_place() {
        // A picture of 64 x 64 has 64, 16 and 4 places.
        let sizes = [64, 16, 4];
        let list = |width: usize| sizes.map(|n| vec![0.0_f32; n * width]);
        let (mut chances, mut objects, mut boxes, mut marks) =
            (list(1), list(1), list(4), list(10));
        // At column 3 of row 2 in the finest grid, 16 pixels wide and 24 high.
        let place = 2 * 8 + 3;
        chances[0][place] = 0.9;
        objects[0][place] = 0.9;
        boxes[0][place * 4..][..4].copy_from_slice(&[0.5, 0.25, 2.0_f32.ln(), 3.0_f32.ln()]);
        marks[0][place * 10..][..2].copy_from_slice(&[1.0, -1.0]);
        // A larger one that is hardly a face.
        chances[2][0] = 0.5;
        objects[2][0] = 0.5;
        let found: Vec<_> = [chances, objects, boxes, marks]
            .into_iter()
            .flatten()
            .collect();
        let spot = best(&found, 64).unwrap();
        assert!((spot.score - 0.9).abs() < 1e-6);
        let expected = [28.0 - 8.0, 18.0 - 12.0, 16.0, 24.0];
        assert!(
            spot.area
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-3),
            "{:?}",
            spot.area
        );
        assert_eq!(spot.marks[0], [32.0, 8.0]);
        assert!(best(&vec![vec![0.0; 40]; 12], 64).is_none());
        assert!(best(&[], 64).is_none());
    }

    #[test]
    fn a_tilted_face_is_put_upright() {
        // The places turned by 30 degrees, three times as large and moved.
        let (sin, cos) = 30.0_f32.to_radians().sin_cos();
        let turn = |[x, y]: [f32; 2]| {
            [
                3.0 * (cos * x - sin * y) + 50.0,
                3.0 * (sin * x + cos * y) - 20.0,
            ]
        };
        let m = upright(&PLACES.map(turn));
        for [x, y] in PLACES {
            let [u, v] = turn([x, y]);
            assert!((m[0] * x + m[1] * y + m[2] - u).abs() < 0.01);
            assert!((m[3] * x + m[4] * y + m[5] - v).abs() < 0.01);
        }
    }

    #[test]
    fn likeness_needs_the_same_model() {
        assert!((likeness(&[0.6, 0.8], &[0.6, 0.8]) - 1.0).abs() < 1e-6);
        assert!(likeness(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert!(likeness(&[1.0], &[1.0, 0.0]) < 0.0);
    }

    #[test]
    fn a_face_from_the_front_is_better() {
        let face = |nose: f32, height: f32| Face {
            score: 0.9,
            area: [0.0, 0.0, height * 0.7, height],
            marks: [[0.0, 0.0], [10.0, 0.0], [nose, 5.0], [2.0, 9.0], [8.0, 9.0]],
            vector: vec![],
            picture: Photo::new(1, 1, vec![0; 3]).unwrap(),
        };
        assert!(face(5.0, 80.0).quality() > face(10.0, 80.0).quality());
        assert!(face(5.0, 80.0).quality() > face(5.0, 40.0).quality());
    }
}
