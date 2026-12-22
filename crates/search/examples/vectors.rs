//! Prints vectors of pictures (files ending with .jpg) and questions, one JSON
//! per line, to compare them with other implementations.
//!
//!     vectors LIBONNXRUNTIME FOLDER_OF_MODEL PICTURE_OR_QUESTION...

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use gpu::Runtime;
use search::{Eye, Reader};

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let runtime = words.next().context("which library?")?;
    let folder = words.next().context("which model?")?;
    let runtime = Runtime::load(Path::new(&runtime))?;
    let mut eye = Eye::open(&runtime, Path::new(&folder))?;
    let mut reader = Reader::open(&runtime, Path::new(&folder))?;
    for word in words {
        let (vector, took) = if word.ends_with(".jpg") {
            let jpeg = std::fs::read(&word)?;
            let started = Instant::now();
            (eye.look(&jpeg)?, started.elapsed())
        } else {
            let started = Instant::now();
            (reader.read(&word)?, started.elapsed())
        };
        let line = serde_json::json!({
            "of": word,
            "ms": took.as_millis() as u64,
            "vector": vector,
        });
        println!("{line}");
    }
    Ok(())
}
