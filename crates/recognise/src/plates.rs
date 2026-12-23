//! Finds the number plate of a vehicle and reads it.

use std::path::Path;

use anyhow::{Result, ensure};
use gpu::{PlainModel, Runtime};

use crate::photo::{Scene, planes, within};
use crate::{Facts, load};

/// The detector gives low numbers, 0.11 to 0.15 for plates that can be read.
const LEAST_SCORE: f32 = 0.06;
/// Places looked at in one picture.
const MOST_PLACES: usize = 3;
/// Letters lower than this many pixels are guessed, not read.
const LEAST_HEIGHT: f32 = 10.0;
/// Width relative to height: from plates of motorcycles to the longest ones.
const SHAPES: std::ops::RangeInclusive<f32> = 0.8..=8.0;
/// Each letter has to be at least this certain.
const LEAST_SURE: f32 = 0.5;
const LENGTHS: std::ops::RangeInclusive<usize> = 4..=10;

#[derive(Debug, Clone, PartialEq)]
pub struct Plate {
    pub text: String,
    /// How certain the least certain letter is, from 0 to 1.
    pub sure: f32,
    /// Left, top, width and height in pixels.
    pub area: [f32; 4],
}

pub struct Plates {
    finder: PlainModel,
    reader: PlainModel,
    find: Facts,
    read: Facts,
}

fn on_vehicle(middle: [f32; 2], vehicle: [f32; 4]) -> bool {
    let place = within(middle, vehicle);
    place.iter().all(|v| (0.0..=1.0).contains(v))
}

/// The likely places of the plate of the vehicle, the best first.
fn places(scores: &[f32], boxes: &[f32], scene: &Scene) -> Vec<[f32; 4]> {
    let (width, height) = (scene.photo.width as f32, scene.photo.height as f32);
    let mut found: Vec<(f32, [f32; 4])> = scores
        .iter()
        .zip(boxes.as_chunks::<4>().0)
        .map(|(score, b)| (1.0 / (1.0 + (-score).exp()), b))
        .filter(|(score, _)| *score >= LEAST_SCORE)
        .map(|(score, [x, y, w, h])| {
            let (w, h) = (w * width, h * height);
            (score, [x * width - w / 2.0, y * height - h / 2.0, w, h])
        })
        .filter(|(_, [_, _, w, h])| *h >= LEAST_HEIGHT && SHAPES.contains(&(w / h)))
        .filter(|(_, area)| scene.owns(*area, on_vehicle))
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found
        .into_iter()
        .take(MOST_PLACES)
        .map(|(_, b)| b)
        .collect()
}

/// One row of chances for each place of a letter. The last letter of the
/// alphabet stands for nothing.
fn spell(chances: &[f32], alphabet: &[char]) -> Option<(String, f32)> {
    let (nothing, _) = alphabet.split_last()?;
    let mut text = String::new();
    let mut sure = 1.0_f32;
    for row in chances.chunks_exact(alphabet.len()) {
        let best = row.iter().zip(alphabet).max_by(|a, b| a.0.total_cmp(b.0));
        let (chance, letter) = best?;
        // Also where it sees no letter it may be wrong.
        sure = sure.min(*chance);
        if letter != nothing {
            text.push(*letter);
        }
    }
    (LENGTHS.contains(&text.len()) && sure >= LEAST_SURE).then_some((text, sure))
}

impl Plates {
    pub fn open(runtime: &Runtime, folder: &Path) -> Result<Self> {
        let (finder, find) = load(runtime, folder, "plate")?;
        let (reader, read) = load(runtime, folder, "letters")?;
        ensure!(read.alphabet.len() > 1, "the model has no alphabet");
        Ok(Self {
            finder,
            reader,
            find,
            read,
        })
    }

    /// The plate of the vehicle this is about, if it can be read.
    pub fn read(&mut self, scene: &Scene) -> Result<Option<Plate>> {
        let photo = &scene.photo;
        let (height, width) = (self.find.input[2] as usize, self.find.input[3] as usize);
        let whole = [0.0, 0.0, photo.width as f32, photo.height as f32];
        let picture = planes(&photo.part(whole, width, height), [0, 1, 2]);
        let found = self.finder.run_all(&self.find.input, picture)?;
        let [scores, boxes] = found.as_slice() else {
            anyhow::bail!("the model for plates gives {} results", found.len());
        };
        let alphabet: Vec<char> = self.read.alphabet.chars().collect();
        let (height, width) = (self.read.input[1] as usize, self.read.input[2] as usize);
        let mut best: Option<Plate> = None;
        for area in places(scores, boxes, scene) {
            let letters = photo.part(area, width, height);
            let letters = letters.into_iter().flatten().map(f32::round).collect();
            let chances = self.reader.run(&self.read.input, letters)?;
            let Some((text, sure)) = spell(&chances, &alphabet) else {
                continue;
            };
            if best.as_ref().is_none_or(|b| b.sure < sure) {
                best = Some(Plate { text, sure, area });
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Photo;

    #[test]
    fn only_places_that_look_like_a_plate_are_read() {
        let score = |s: f32| (s / (1.0 - s)).ln();
        let scores = [0.10, 0.14, 0.05, 0.2, 0.2].map(score);
        let boxes = [
            [0.5, 0.5, 0.2, 0.1],
            [0.25, 0.8, 0.2, 0.1],
            [0.5, 0.5, 0.2, 0.1],
            // Too low, and far too long.
            [0.5, 0.5, 0.03, 0.01],
            [0.5, 0.5, 0.9, 0.05],
        ];
        let mut scene = Scene {
            photo: Photo::new(400, 300, vec![0; 360_000]).unwrap(),
            object: [0.0, 0.0, 400.0, 300.0],
            others: vec![],
        };
        let found = places(&scores, boxes.as_flattened(), &scene);
        assert_eq!(found.len(), 2, "{found:?}");
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        assert!(near(found[0], [60.0, 225.0, 80.0, 30.0]), "{found:?}");
        assert!(near(found[1], [160.0, 135.0, 80.0, 30.0]), "{found:?}");
        // The better one is on the car in front, the other one could be on both.
        scene.object = [150.0, 0.0, 250.0, 300.0];
        let own = places(&scores, boxes.as_flattened(), &scene);
        assert_eq!(own, found[1..]);
        scene.others = vec![[0.0, 100.0, 220.0, 200.0]];
        assert!(places(&scores, boxes.as_flattened(), &scene).is_empty());
    }

    #[test]
    fn a_plate_is_spelled_or_left_out() {
        let alphabet: Vec<char> = "AB1_".chars().collect();
        let row = |letter: char, chance: f32| {
            let rest = (1.0 - chance) / 3.0;
            alphabet
                .iter()
                .map(|c| if *c == letter { chance } else { rest })
                .collect::<Vec<_>>()
        };
        let text = |rows: &[(char, f32)]| {
            let chances: Vec<f32> = rows.iter().flat_map(|(c, p)| row(*c, *p)).collect();
            spell(&chances, &alphabet)
        };
        let good = text(&[('1', 0.9), ('A', 0.8), ('B', 1.0), ('1', 1.0), ('_', 1.0)]);
        assert_eq!(good, Some(("1AB1".into(), 0.8)));
        // One doubtful letter spoils it, and two letters are no plate.
        assert_eq!(
            text(&[('1', 1.0), ('A', 0.4), ('B', 1.0), ('1', 1.0)]),
            None
        );
        assert_eq!(
            text(&[('1', 1.0), ('A', 1.0), ('_', 1.0), ('_', 1.0)]),
            None
        );
        assert_eq!(spell(&[], &[]), None);
    }
}
