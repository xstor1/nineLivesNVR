//! Turns a cat or a dog into numbers that are alike for the same animal, also from another
//! side and by another camera.

use std::path::Path;

use anyhow::{Result, ensure};
use gpu::{PlainModel, Runtime};

use crate::figures::unit;
use crate::photo::{Photo, Scene, planes};
use crate::{Facts, load};

const NAME: &str = "pet";
/// The root of the area in pixels. On something smaller there is too little to see.
const LEAST: f32 = 60.0;
/// From this size on people can tell which animal it is.
const CLEAR: f32 = 120.0;
/// So much of the animal may be covered by another one. With more, the numbers would be
/// those of both.
const COVERED: f32 = 0.25;
/// Of the picture that is kept.
const LONGEST: usize = 320;

pub struct Pet {
    pub picture: Photo,
    /// Numbers of length 1.
    pub vector: Vec<f32>,
    /// From 1 on people can tell which one it is.
    pub quality: f32,
}

pub struct Pets {
    model: PlainModel,
    facts: Facts,
}

fn covered(area: [f32; 4], other: [f32; 4]) -> f32 {
    let side = |i: usize| {
        let end = (area[i] + area[i + 2]).min(other[i] + other[i + 2]);
        (end - area[i].max(other[i])).max(0.0)
    };
    side(0) * side(1) / (area[2] * area[3]).max(1.0)
}

/// The quality of a picture of this animal, or `None` if it is too small or another one is in
/// front of it or behind it.
fn quality(scene: &Scene) -> Option<f32> {
    let [_, _, width, height] = scene.object;
    let size = (width.max(0.0) * height.max(0.0)).sqrt();
    let alone = |other: &[f32; 4]| covered(scene.object, *other) <= COVERED;
    (size >= LEAST && scene.others.iter().all(alone)).then_some(size / CLEAR)
}

impl Pets {
    pub fn open(runtime: &Runtime, folder: &Path) -> Result<Self> {
        let (model, facts) = load(runtime, folder, NAME)?;
        ensure!(
            facts.input[..2] == [1, 3],
            "the model wants no single picture"
        );
        Ok(Self { model, facts })
    }

    pub fn look(&mut self, scene: &Scene) -> Result<Option<Pet>> {
        let Some(quality) = quality(scene) else {
            return Ok(None);
        };
        Ok(Some(Pet {
            vector: self.numbers(&scene.photo, scene.object)?,
            picture: scene.photo.cut(scene.object, LONGEST),
            quality,
        }))
    }

    /// For a picture that shows nothing but the animal.
    pub fn whole(&mut self, photo: &Photo) -> Result<Vec<f32>> {
        self.numbers(photo, [0.0, 0.0, photo.width as f32, photo.height as f32])
    }

    fn numbers(&mut self, photo: &Photo, area: [f32; 4]) -> Result<Vec<f32>> {
        let side = |n: usize| self.facts.input[n] as usize;
        // Squeezed to a square. With a border, or only the middle, it was not better.
        let pixels = photo.part(area, side(3), side(2));
        let numbers = planes(&pixels, [0, 1, 2]);
        unit(self.model.run(&self.facts.input, numbers)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_animal_that_can_be_seen_alone_counts() {
        let of = |object: [f32; 4], others: &[[f32; 4]]| {
            let photo = Photo::new(1, 1, vec![0; 3]).unwrap();
            quality(&Scene {
                photo,
                object,
                others: others.to_vec(),
            })
        };
        assert_eq!(of([0.0, 0.0, 240.0, 60.0], &[]), Some(1.0));
        assert_eq!(of([0.0, 0.0, 50.0, 60.0], &[]), None);
        assert_eq!(of([0.0, 0.0, -9.0, -900.0], &[]), None);
        // Another one beside it, and one that lies on it.
        let cat = [100.0, 100.0, 120.0, 120.0];
        assert_eq!(of(cat, &[[200.0, 100.0, 120.0, 120.0]]), Some(1.0));
        assert_eq!(of(cat, &[[150.0, 100.0, 120.0, 120.0]]), None);
    }
}
