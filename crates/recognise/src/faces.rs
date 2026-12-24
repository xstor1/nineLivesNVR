//! Finds a face and turns it into numbers that are alike for the same person.

use std::path::Path;

use anyhow::{Result, ensure};
use gpu::{PlainModel, Runtime};

use crate::photo::{Photo, Scene, planes, within};
use crate::{Facts, load};

/// From here on a face belongs to a person, both without what all faces share, see
/// [`crate::own_traits`]. Of 1115 strangers 2.9 % got the name of one of two people. With
/// 0.35 it was 0.3 %, but four of ten faces of a home lost their name, see
/// `docs/reports/2026-12-24-names-for-faces.md`.
pub const ALIKE: f32 = 0.25;
/// Height in pixels. Of lower ones a third of the people is not recognised.
pub const LEAST_FACE: f32 = 30.0;
const LEAST_SCORE: f32 = 0.7;
/// From here on a face is clear. Chosen by looking at 51 faces from one home.
const STRONG: f32 = 7.0;
const SHARP: f32 = 0.18;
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
/// Where on a person the face is: not at the side, where somebody else looks out
/// from behind, and not at the feet.
const ACROSS: std::ops::RangeInclusive<f32> = 0.15..=0.85;
const DOWN: std::ops::RangeInclusive<f32> = -0.05..=0.6;
/// If another face is at least this large in comparison, nobody knows whose it is.
const AS_LARGE: f32 = 0.6;

#[derive(Clone)]
pub struct Face {
    pub score: f32,
    /// Left, top, width and height in pixels.
    pub area: [f32; 4],
    /// Of length 1, see [`likeness`].
    pub vector: Vec<f32>,
    /// Length of the numbers before they were brought to 1. It is small for what is
    /// hardly a face: the back of a head, an arm.
    strength: f32,
    sharpness: f32,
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

#[derive(Clone)]
struct Spot {
    score: f32,
    area: [f32; 4],
    marks: [[f32; 2]; 5],
}

impl Spot {
    /// The larger, the more likely it is the face the picture is about.
    fn weight(&self) -> f32 {
        self.score * self.area[3].sqrt()
    }
}

/// All faces, the largest first. `found` are chances, objects, boxes and marks,
/// three of each.
fn spots(found: &[Vec<f32>], width: usize) -> Vec<Spot> {
    let mut spots: Vec<Spot> = Vec::new();
    for (level, step) in STEPS.into_iter().enumerate() {
        // What is missing contains no face.
        let list = |kind: usize| found.get(3 * kind + level).map_or(&[][..], Vec::as_slice);
        let (chances, objects) = (list(0), list(1));
        let (boxes, marks) = (list(2).as_chunks::<4>().0, list(3).as_chunks::<10>().0);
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
            let (x, y) = ((column + x) * step, (row + y) * step);
            let mut places = [[0.0; 2]; 5];
            for (place, [x, y]) in places.iter_mut().zip(marks.as_chunks::<2>().0) {
                *place = [(column + x) * step, (row + y) * step];
            }
            spots.push(Spot {
                score,
                area: [x - w / 2.0, y - h / 2.0, w, h],
                marks: places,
            });
        }
    }
    spots.sort_by(|a, b| b.weight().total_cmp(&a.weight()));
    // The same face is found in several places.
    let mut apart: Vec<Spot> = Vec::new();
    for spot in spots {
        let [x, y, w, h] = spot.area;
        let middle = [x + w / 2.0, y + h / 2.0];
        let inside = |area| within(middle, area).iter().all(|v| (0.0..=1.0).contains(v));
        if !apart.iter().any(|a| inside(a.area)) {
            apart.push(spot);
        }
    }
    apart
}

fn on_person(middle: [f32; 2], person: [f32; 4]) -> bool {
    let [x, y] = within(middle, person);
    ACROSS.contains(&x) && DOWN.contains(&y)
}

/// The face of the person in the scene. Rather none than the one of a neighbour.
fn own(spots: Vec<Spot>, scene: &Scene) -> Option<Spot> {
    let mut own = spots.into_iter().filter(|s| scene.owns(s.area, on_person));
    let first = own.next()?;
    let doubt = |s: Spot| s.area[3] >= first.area[3] * AS_LARGE;
    (!own.any(doubt)).then_some(first)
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

/// How much detail there is between the eyebrows and the mouth of an upright face.
fn sharpness(face: &[[f32; 3]], width: usize) -> f32 {
    let height = face.len() / width.max(1);
    let grey = |x: usize, y: usize| {
        let pixel = face.get(y * width + x);
        pixel.map_or(0.0, |[r, g, b]| 0.3 * r + 0.59 * g + 0.11 * b)
    };
    let part = |size: usize, share: f32| (size as f32 * share) as usize;
    let (mut count, mut edges, mut sum, mut squares) = (0.0_f32, 0.0, 0.0, 0.0);
    for y in part(height, 0.35).max(1)..part(height, 0.9) {
        for x in part(width, 0.25).max(1)..part(width, 0.75) {
            let here = grey(x, y);
            let around = grey(x - 1, y) + grey(x + 1, y) + grey(x, y - 1) + grey(x, y + 1);
            count += 1.0;
            edges += (4.0 * here - around).powi(2);
            sum += here;
            squares += here * here;
        }
    }
    let count = count.max(1.0);
    let spread = (squares / count - (sum / count).powi(2)).max(0.0).sqrt();
    (edges / count).sqrt() / (spread + 4.0)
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

    /// The largest face on a picture that somebody chose, if it is at least so many
    /// pixels high.
    pub fn look(&mut self, photo: &Photo, least: f32) -> Result<Option<Face>> {
        let largest = self.find(photo)?.into_iter().next();
        self.know(photo, largest, least)
    }

    /// The face of the person this is about.
    pub fn look_at(&mut self, scene: &Scene, least: f32) -> Result<Option<Face>> {
        let own = own(self.find(&scene.photo)?, scene);
        self.know(&scene.photo, own, least)
    }

    fn find(&mut self, photo: &Photo) -> Result<Vec<Spot>> {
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
        let mut spots = spots(&found, width);
        for spot in &mut spots {
            spot.area = spot.area.map(|v| v * scale);
            spot.marks = spot.marks.map(|m| m.map(|v| v * scale));
        }
        Ok(spots)
    }

    fn know(&mut self, photo: &Photo, spot: Option<Spot>, least: f32) -> Result<Option<Face>> {
        let Some(Spot { score, area, marks }) = spot.filter(|s| s.area[3] >= least) else {
            return Ok(None);
        };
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
            score,
            area,
            vector,
            strength: length,
            sharpness: sharpness(&face, width),
            picture: photo.cut(around, LONGEST),
        }))
    }
}

impl Face {
    /// How well a person can be recognised from it. From 1 on people can tell who it
    /// is, too.
    pub fn quality(&self) -> f32 {
        (self.strength / STRONG).min(self.sharpness / SHARP)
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
        let spots_found = spots(&found, 64);
        assert_eq!(spots_found.len(), 1);
        let spot = &spots_found[0];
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
        assert!(spots(&vec![vec![0.0; 40]; 12], 64).is_empty());
        assert!(spots(&[], 64).is_empty());
    }

    #[test]
    fn a_face_belongs_to_one_person_or_to_nobody() {
        let spot = |x: f32, y: f32, height: f32| Spot {
            score: 0.9,
            area: [x - height * 0.4, y - height / 2.0, height * 0.8, height],
            marks: [[0.0; 2]; 5],
        };
        let scene = |others: &[[f32; 4]]| Scene {
            photo: Photo::new(1, 1, vec![0; 3]).unwrap(),
            object: [100.0, 50.0, 200.0, 600.0],
            others: others.to_vec(),
        };
        let place = |spots: &[Spot], others: &[[f32; 4]]| {
            own(spots.to_vec(), &scene(others)).map(|s| s.area[0] + s.area[2] / 2.0)
        };
        let mine = spot(200.0, 100.0, 80.0);
        assert_eq!(place(std::slice::from_ref(&mine), &[]), Some(200.0));
        // Somebody closer to the camera stands at the edge or in front.
        let theirs = [spot(300.0, 120.0, 120.0), mine.clone()];
        assert_eq!(place(&theirs, &[]), Some(200.0));
        assert_eq!(place(&theirs[..1], &[]), None);
        assert_eq!(place(&[spot(200.0, 550.0, 120.0)], &[]), None);
        // Two of the same size, but a small one far behind does not matter.
        assert_eq!(place(&[spot(160.0, 110.0, 70.0), mine.clone()], &[]), None);
        let far = spot(160.0, 110.0, 30.0);
        assert_eq!(place(&[mine.clone(), far], &[]), Some(200.0));
        // Where two people overlap, it could be the face of either.
        assert_eq!(place(&[mine], &[[150.0, 40.0, 200.0, 600.0]]), None);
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
    fn only_a_clear_face_has_a_good_quality() {
        // A sharp edge and the same smeared over fifteen pixels, as by moving.
        let edge = |x: usize| if x < 56 { 40.0 } else { 200.0 };
        let sharp = |x: usize| [edge(x); 3];
        let smeared = |x: usize| [(x..x + 15).map(edge).sum::<f32>() / 15.0; 3];
        let picture = |line: &dyn Fn(usize) -> [f32; 3]| -> Vec<_> {
            (0..112 * 112).map(|i| line(i % 112)).collect()
        };
        let face = |strength: f32, line: &dyn Fn(usize) -> [f32; 3]| {
            let face = Face {
                score: 0.9,
                area: [0.0, 0.0, 70.0, 100.0],
                vector: vec![],
                strength,
                sharpness: sharpness(&picture(line), 112),
                picture: Photo::new(1, 1, vec![0; 3]).unwrap(),
            };
            face.quality()
        };
        assert!(face(9.0, &sharp) > 1.0);
        assert!(face(9.0, &smeared) < 0.5);
        assert!(face(9.0, &|_| [90.0; 3]) < 0.1, "nothing to see");
        // The back of a head can be sharp.
        assert!(face(5.0, &sharp) < 1.0);
        assert!(sharpness(&[], 112).abs() < 1e-6);
    }
}
