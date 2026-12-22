//! Prints the tokens of questions, one question per line, to compare them with
//! the library the model came with.
//!
//!     tokens LIBONNXRUNTIME FOLDER_OF_MODEL < QUESTIONS

use std::path::Path;

use anyhow::{Context, Result};
use gpu::Runtime;
use search::Reader;

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let runtime = words.next().context("which library?")?;
    let folder = words.next().context("which model?")?;
    let runtime = Runtime::load(Path::new(&runtime))?;
    let reader = Reader::open(&runtime, Path::new(&folder))?;
    for question in std::io::stdin().lines() {
        println!("{}", serde_json::to_string(&reader.tokens(&question?))?);
    }
    Ok(())
}
