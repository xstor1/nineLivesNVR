//! Turns a person into numbers that are alike for the same person in the same clothes,
//! also from another camera.

use std::path::Path;

use anyhow::{Result, ensure};
use gpu::{PlainModel, Runtime};

use crate::photo::{Scene, planes};
use crate::{Facts, load};

const NAME: &str = "figure";
/// Height and width in pixels. On something smaller there is too little to see.
const LEAST: [f32; 2] = [64.0, 24.0];

pub struct Figures {
    model: PlainModel,
    facts: Facts,
}

impl Figures {
    /// Images without this model work as well.
    pub fn exist(folder: &Path) -> bool {
        folder.join(format!("{NAME}.onnx")).exists()
    }

    pub fn open(runtime: &Runtime, folder: &Path) -> Result<Self> {
        let (model, facts) = load(runtime, folder, NAME)?;
        ensure!(
            facts.input[..2] == [1, 3],
            "the model wants no single picture"
        );
        Ok(Self { model, facts })
    }

    /// Numbers of different sources cannot be compared.
    pub fn source(&self) -> &str {
        &self.facts.source
    }

    /// Numbers of length 1, or `None` if the person is too small.
    pub fn look(&mut self, scene: &Scene) -> Result<Option<Vec<f32>>> {
        let [_, _, width, height] = scene.object;
        if height < LEAST[0] || width < LEAST[1] {
            return Ok(None);
        }
        let side = |n: usize| self.facts.input[n] as usize;
        let pixels = scene.photo.part(scene.object, side(3), side(2));
        let numbers = planes(&pixels, [0, 1, 2]);
        unit(self.model.run(&self.facts.input, numbers)?).map(Some)
    }
}

fn unit(mut numbers: Vec<f32>) -> Result<Vec<f32>> {
    let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
    ensure!(
        length.is_finite() && length > 1e-6,
        "the model for people gave no usable numbers"
    );
    numbers.iter_mut().for_each(|n| *n /= length);
    Ok(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_to_be_usable() {
        assert_eq!(unit(vec![3.0, 4.0]).unwrap(), [0.6, 0.8]);
        assert!(unit(vec![0.0; 3]).is_err());
        assert!(unit(vec![1.0, f32::NAN]).is_err());
    }
}
