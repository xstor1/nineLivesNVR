//! Reads number plates and recognises faces, figures, cats and dogs in pictures of single
//! objects.
//!
//! Everything runs on the processor. It is asked a few times for an event, not for
//! every picture of a camera, so the graphics card stays free for the detection.
//!
//! The models are prepared by `models/export_details.py`. What was measured and
//! why these: `docs/adr/0016-plates-and-faces.md` and `docs/adr/0029-cats-and-dogs.md`.

mod common;
mod faces;
mod figures;
mod pets;
mod photo;
mod plates;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use gpu::{PlainModel, Runtime};
use serde::Deserialize;

pub use common::own_traits;
pub use faces::{ALIKE, Face, Faces, LEAST_FACE, likeness};
pub use figures::Figures;
pub use pets::{Pet, Pets};
pub use photo::{Photo, Scene};
pub use plates::{Plate, Plates};

/// Threads for one model. The work is rare and may take its time.
const THREADS: usize = 2;

/// What `models/export_details.py` writes into a model.
#[derive(Deserialize)]
struct Facts {
    input: Vec<i64>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    alphabet: String,
}

fn load(runtime: &Runtime, folder: &Path, name: &str) -> Result<(PlainModel, Facts)> {
    let model = PlainModel::load(runtime, &folder.join(format!("{name}.onnx")), THREADS)?;
    let facts: Facts = serde_json::from_str(model.facts())
        .with_context(|| format!("the model {name} has an unknown description"))?;
    ensure!(
        facts.input.len() == 4 && facts.input.iter().all(|n| (1..=4096).contains(n)),
        "the model {name} takes something else than pictures"
    );
    Ok((model, facts))
}
