//! Turns pictures and questions into vectors that can be compared.
//!
//! The model was trained so that a picture and an English text describing it get
//! similar vectors. Files come from `models/export_search.py`. Everything runs on the processor: pictures come
//! rarely and may wait, questions are single.

mod picture;

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use anyhow::{Context, Result, anyhow, ensure};
use gpu::{PlainModel, Runtime};
use serde::Deserialize;
use tokenizers::{EncodeOptions, Tokenizer};

/// Longer questions are cut by the model anyway.
pub const LONGEST_QUESTION: usize = 300;

#[derive(Deserialize)]
struct AboutImages {
    model: String,
    source: String,
    width: usize,
    size: usize,
    mean: [f32; 3],
    deviation: [f32; 3],
}

#[derive(Deserialize)]
struct AboutText {
    source: String,
    width: usize,
    length: usize,
    tokens: usize,
    /// Marks the end of a text.
    end: u32,
    /// Fills the rest.
    padding: u32,
}

/// Understands pictures.
pub struct Eye {
    model: PlainModel,
    about: AboutImages,
}

impl Eye {
    /// `folder` contains the files of the model.
    pub fn open(runtime: &Runtime, folder: &Path) -> Result<Self> {
        // One thread: detection and recording have priority.
        let model = PlainModel::load(runtime, &folder.join("image.onnx"), 1)?;
        let about: AboutImages = serde_json::from_str(model.facts())?;
        ensure!(
            (32..=1024).contains(&about.size) && about.width > 0,
            "the model for searching has an unusual size"
        );
        Ok(Self { model, about })
    }

    /// Vectors of different sources cannot be compared.
    pub fn source(&self) -> &str {
        &self.about.source
    }
    pub fn name(&self) -> &str {
        &self.about.model
    }

    pub fn look(&mut self, jpeg: &[u8]) -> Result<Vec<f32>> {
        let about = &self.about;
        let numbers = picture::prepare(jpeg, about.size, about.mean, about.deviation)?;
        let size = about.size as i64;
        let vector = self.model.run(&[1, 3, size, size], numbers)?;
        checked(vector, self.about.width)
    }
}

/// Understands questions.
pub struct Reader {
    model: PlainModel,
    about: AboutText,
    tokenizer: Tokenizer,
    table: File,
}

impl Reader {
    pub fn open(runtime: &Runtime, folder: &Path) -> Result<Self> {
        let model = PlainModel::load(runtime, &folder.join("text.onnx"), 4)?;
        let about: AboutText = serde_json::from_str(model.facts())?;
        ensure!(
            (2..=1024).contains(&about.length) && about.width > 0,
            "the model for questions has an unusual size"
        );
        let file = folder.join("tokenizer.json");
        let tokenizer = tokenizers::from_file(&file)
            .map_err(|e| anyhow!("cannot use {}: {e}", file.display()))?;
        let file = folder.join("tokens.bin");
        let table = File::open(&file).with_context(|| format!("cannot open {}", file.display()))?;
        ensure!(
            table.metadata()?.len() == (about.tokens * (about.width + 4)) as u64,
            "{} does not belong to the model",
            file.display()
        );
        Ok(Self {
            model,
            about,
            tokenizer,
            table,
        })
    }

    pub fn source(&self) -> &str {
        &self.about.source
    }

    fn tokens(&self, question: &str) -> Result<Vec<u32>> {
        let question: String = question.chars().take(LONGEST_QUESTION).collect();
        // The model has never seen capital letters.
        let question = question.trim().to_lowercase();
        let all = self
            .tokenizer
            .encode(question, &EncodeOptions::default())
            .wait()
            .map_err(|e| anyhow!("cannot read the question: {e}"))?;
        let ids = all.first().context("the question is empty")?.ids();
        Ok(fitted(ids, &self.about))
    }

    /// One row of the table: a scale and 8-bit numbers.
    fn row(&self, token: u32, into: &mut Vec<f32>) -> Result<()> {
        ensure!((token as usize) < self.about.tokens, "an unknown token");
        let mut row = vec![0; self.about.width + 4];
        let place = u64::from(token) * row.len() as u64;
        self.table.read_exact_at(&mut row, place)?;
        let (scale, numbers) = row.split_first_chunk::<4>().context("an empty row")?;
        let scale = f32::from_le_bytes(*scale);
        into.extend(numbers.iter().map(|n| f32::from(*n as i8) * scale));
        Ok(())
    }

    pub fn read(&mut self, question: &str) -> Result<Vec<f32>> {
        let mut numbers = Vec::with_capacity(self.about.length * self.about.width);
        for token in self.tokens(question)? {
            self.row(token, &mut numbers)?;
        }
        let shape = [1, self.about.length as i64, self.about.width as i64];
        let vector = self.model.run(&shape, numbers)?;
        checked(vector, self.about.width)
    }
}

/// The end of the text stays even if it is cut, and the length is always the same.
fn fitted(ids: &[u32], about: &AboutText) -> Vec<u32> {
    let special = |id: &u32| *id == about.end || *id == about.padding;
    let mut ids: Vec<u32> = ids.iter().copied().filter(|id| !special(id)).collect();
    ids.truncate(about.length - 1);
    ids.push(about.end);
    ids.resize(about.length, about.padding);
    ids
}

fn checked(vector: Vec<f32>, width: usize) -> Result<Vec<f32>> {
    ensure!(
        vector.len() == width && vector.iter().all(|v| v.is_finite()),
        "the model for searching gave no usable vector"
    );
    Ok(vector)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_get_the_same_length_and_keep_their_end() {
        let mut about = AboutText {
            source: String::new(),
            width: 8,
            length: 4,
            tokens: 100,
            end: 1,
            padding: 0,
        };
        assert_eq!(fitted(&[7, 8, 1, 0, 0, 0], &about), [7, 8, 1, 0]);
        assert_eq!(fitted(&[7, 8], &about), [7, 8, 1, 0]);
        assert_eq!(fitted(&[7, 8, 9, 10, 11, 1], &about), [7, 8, 9, 1]);
        assert_eq!(fitted(&[], &about), [1, 0, 0, 0]);
        about.padding = 1;
        assert_eq!(fitted(&[7, 1, 1, 1], &about), [7, 1, 1, 1]);
    }

    #[test]
    fn vectors_have_to_be_usable() {
        assert!(checked(vec![0.5; 3], 3).is_ok());
        assert!(checked(vec![0.5; 2], 3).is_err());
        assert!(checked(vec![f32::NAN; 3], 3).is_err());
    }
}
