//! Finds objects in pictures.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use config::Object;
use events::Area;
use gpu::{Cuda, Image, Kernels, Model, Normalisation, Outputs, Runtime, Tensor};
use serde::Deserialize;
use tracing::warn;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection {
    pub object: Object,
    pub score: f32,
    /// How much a truck or a bus looks like a car, for cameras that look for cars
    /// only. The model often cannot tell a van from a truck.
    pub as_car: f32,
    pub area: Area,
}

/// Anything that finds objects. The rest of the analysis knows nothing else
/// about models and their runtimes.
pub trait Detector: Send {
    /// The most pictures it takes at once.
    fn batch(&self) -> usize;
    /// Detections for each picture, including uncertain ones.
    fn detect(&mut self, images: &[&Image]) -> Result<Vec<Vec<Detection>>>;
}

/// Uncertain detections are useful for following a known object, but these are
/// just noise.
pub const LOWEST_SCORE: f32 = 0.15;
/// For models that do not say what suits them.
pub const USUAL_SCORE: f32 = 0.6;
/// Boxes that overlap more than this are the same object.
const SAME_OBJECT: f32 = 0.75;

/// Written into the model by `models/export.py`.
#[derive(Deserialize)]
struct Facts {
    model: String,
    size: usize,
    classes: Vec<String>,
    mean: [f32; 3],
    deviation: [f32; 3],
    min_score: Option<f32>,
}

struct Runner {
    model: Model,
    tensor: Tensor,
}

/// Up to this many pictures are faster one by one than in a batch with gaps.
const ONE_BY_ONE: usize = 2;

/// Runs a model on the graphics card.
pub struct CardDetector {
    pub name: String,
    /// The lowest score that is usually right.
    pub min_score: f32,
    kernels: Arc<Kernels>,
    /// For one picture and for a whole batch. Each always runs with the same
    /// number of pictures, see [`Model::run`].
    single: Runner,
    several: Runner,
    classes: Vec<Option<Object>>,
    normalisation: Normalisation,
}

impl CardDetector {
    pub fn load(
        cuda: &Arc<Cuda>,
        kernels: &Arc<Kernels>,
        runtime: &Runtime,
        file: &Path,
        batch: usize,
    ) -> Result<Self> {
        let model = Model::load(runtime, cuda, file)?;
        let facts: Facts =
            serde_json::from_str(model.facts()).context("the model has a wrong description")?;
        ensure!(
            (32..=2048).contains(&facts.size),
            "the model has a wrong size"
        );
        let known: Vec<_> = facts.classes.iter().map(|c| Object::from_name(c)).collect();
        let unknown = Object::ALL.iter().filter(|o| !known.contains(&Some(**o)));
        let unknown: Vec<_> = unknown.map(|o| o.name()).collect();
        if !unknown.is_empty() {
            warn!("the model cannot find these: {}", unknown.join(", "));
        }
        let mut detector = Self {
            name: facts.model,
            min_score: facts.min_score.unwrap_or(USUAL_SCORE),
            kernels: kernels.clone(),
            single: Runner {
                model,
                tensor: Tensor::new(cuda, 1, facts.size)?,
            },
            several: Runner {
                model: Model::load(runtime, cuda, file)?,
                tensor: Tensor::new(cuda, batch, facts.size)?,
            },
            classes: known,
            normalisation: Normalisation {
                mean: facts.mean,
                deviation: facts.deviation,
            },
        };
        // The first runs are slow and take most of the memory. Both should
        // happen before cameras wait.
        for runner in [&mut detector.single, &mut detector.several] {
            runner.model.run(&mut runner.tensor)?;
        }
        Ok(detector)
    }
}

impl Detector for CardDetector {
    fn batch(&self) -> usize {
        self.several.tensor.batch
    }

    fn detect(&mut self, images: &[&Image]) -> Result<Vec<Vec<Detection>>> {
        let runner = if images.len() <= ONE_BY_ONE {
            &mut self.single
        } else {
            &mut self.several
        };
        let mut found = Vec::with_capacity(images.len());
        for part in images.chunks(runner.tensor.batch) {
            for (place, image) in part.iter().enumerate() {
                self.kernels
                    .to_tensor(image, &mut runner.tensor, place, self.normalisation)?;
            }
            let out = runner.model.run(&mut runner.tensor)?;
            ensure!(
                out.classes == self.classes.len(),
                "the model does not match its description"
            );
            // Places that were not filled show an older picture.
            found.extend((0..part.len()).map(|n| detections(&out, n, &self.classes)));
        }
        Ok(found)
    }
}

fn detections(out: &Outputs, picture: usize, classes: &[Option<Object>]) -> Vec<Detection> {
    let start = picture * out.candidates;
    let mut found: Vec<Detection> = (start..start + out.candidates)
        .filter_map(|c| {
            let scores = out.scores.get(c * out.classes..(c + 1) * out.classes)?;
            let (object, score) = classes
                .iter()
                .zip(scores)
                .filter_map(|(o, s)| Some(((*o)?, *s)))
                .max_by(|a, b| a.1.total_cmp(&b.1))?;
            let &[x, y, w, h] = out.boxes.get(c * 4..c * 4 + 4)? else {
                return None;
            };
            let area = area(x, y, w, h)?;
            let car = classes.iter().position(|o| *o == Some(Object::Car));
            let car = car.and_then(|i| scores.get(i)).copied();
            let large = matches!(object, Object::Truck | Object::Bus);
            (score >= LOWEST_SCORE).then_some(Detection {
                object,
                score,
                as_car: car.filter(|_| large).unwrap_or(0.0),
                area,
            })
        })
        .collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Detection> = Vec::new();
    for d in found {
        if kept.iter().all(|k| overlap(&k.area, &d.area) < SAME_OBJECT) {
            kept.push(d);
        }
    }
    kept
}

/// From centre and size, cut at the edges of the picture.
fn area(x: f32, y: f32, w: f32, h: f32) -> Option<Area> {
    if ![x, y, w, h].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (left, top) = ((x - w / 2.0).max(0.0), (y - h / 2.0).max(0.0));
    let (right, bottom) = ((x + w / 2.0).min(1.0), (y + h / 2.0).min(1.0));
    (right > left && bottom > top).then_some(Area {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    })
}

/// Common part of two areas relative to both together, from 0 to 1.
pub fn overlap(a: &Area, b: &Area) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    w * h / (a.w * a.h + b.w * b.h - w * h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_become_detections() {
        let classes = [Some(Object::Person), None, Some(Object::Car)];
        #[rustfmt::skip]
        let scores = vec![
            0.0; 3 * 4 // the first picture is empty
        ].into_iter().chain([
            0.9, 0.1, 0.2, // a person
            0.8, 0.0, 0.0, // the same one again
            0.3, 0.9, 0.7, // a car; the best class is not wanted
            0.1, 0.0, 0.1, // noise
        ]).collect();
        #[rustfmt::skip]
        let boxes = vec![0.5; 4 * 4].into_iter().chain([
            0.5, 0.5, 0.2, 0.4,
            0.505, 0.5, 0.2, 0.4,
            0.95, 0.5, 0.2, 0.2,
            0.5, 0.5, 0.1, 0.1,
        ]).collect();
        let out = Outputs {
            scores,
            boxes,
            candidates: 4,
            classes: 3,
        };
        assert!(detections(&out, 0, &classes).is_empty());
        let found = detections(&out, 1, &classes);
        let summary: Vec<_> = found.iter().map(|d| (d.object, d.score)).collect();
        assert_eq!(summary, [(Object::Person, 0.9), (Object::Car, 0.7)]);
        // Cut at the right edge.
        let a = found[1].area;
        assert!((a.x - 0.85).abs() < 1e-5 && (a.x + a.w - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_truck_tells_how_much_it_is_like_a_car() {
        let classes = [Some(Object::Car), Some(Object::Truck)];
        let out = Outputs {
            scores: vec![0.4, 0.8, 0.9, 0.3],
            boxes: vec![0.2, 0.5, 0.2, 0.2, 0.8, 0.5, 0.2, 0.2],
            candidates: 2,
            classes: 2,
        };
        let found = detections(&out, 0, &classes);
        let summary: Vec<_> = found.iter().map(|d| (d.object, d.as_car)).collect();
        assert_eq!(summary, [(Object::Car, 0.0), (Object::Truck, 0.4)]);
    }

    #[test]
    fn nonsense_from_the_model_is_ignored() {
        assert_eq!(area(f32::NAN, 0.5, 0.1, 0.1), None);
        assert_eq!(area(0.5, 0.5, -0.1, 0.1), None);
        assert_eq!(area(2.0, 0.5, 0.1, 0.1), None);
    }
}
