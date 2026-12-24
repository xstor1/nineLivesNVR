//! Measures reading and recognising with the published test sets, see
//! `docs/reports/2026-12-23-plates-and-faces.md`.
//!
//!     measure LIBRARY MODELS plates benchmarks/endtoend/eu
//!     measure LIBRARY MODELS faces lfw pairs.txt PART PARTS

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use gpu::Runtime;
use recognise::{ALIKE, Faces, Photo, Plates, Scene, likeness, own_traits};

fn photo(file: &Path) -> Result<Photo> {
    Photo::from_jpeg(&std::fs::read(file)?).with_context(|| file.display().to_string())
}

fn plates(mut plates: Plates, folder: &Path) -> Result<()> {
    let plain = |t: &str| {
        t.to_uppercase()
            .replace([' ', '-'], "")
            .replace('O', "0")
            .replace('I', "1")
    };
    let (mut all, mut right, mut wrong, mut spent) = (0, 0, 0, 0.0);
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "txt") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let expected = plain(text.trim().split('\t').next_back().unwrap_or_default());
        let photo = photo(&path.with_extension("jpg"))?;
        let scene = Scene {
            object: [0.0, 0.0, photo.width as f32, photo.height as f32],
            others: Vec::new(),
            photo,
        };
        let started = Instant::now();
        let found = plates.read(&scene)?;
        spent += started.elapsed().as_secs_f64();
        all += 1;
        match found {
            Some(p) if plain(&p.text) == expected => right += 1,
            Some(p) => {
                println!("{} instead of {expected}, sure {:.2}", p.text, p.sure);
                wrong += usize::from(p.sure >= 0.9);
            }
            None => println!("{expected} not read"),
        }
    }
    let each = spent / f64::from(all.max(1)) * 1000.0;
    println!("{right} of {all} read, {wrong} wrong and sure, {each:.0} ms each");
    Ok(())
}

fn faces(mut faces: Faces, folder: &Path, pairs: &Path, part: usize, parts: usize) -> Result<()> {
    let text = std::fs::read_to_string(pairs)?;
    let mut known: HashMap<String, Option<Vec<f32>>> = HashMap::new();
    let mut vector = |name: &str, number: &str| -> Result<Option<Vec<f32>>> {
        let file = format!("{name}/{name}_{number:0>4}.jpg");
        if let Some(vector) = known.get(&file) {
            return Ok(vector.clone());
        }
        let face = faces.look(&photo(&folder.join(&file))?, 1.0)?;
        let vector = face.map(|f| f.vector);
        known.insert(file, vector.clone());
        Ok(vector)
    };
    let (mut same, mut alike, mut other, mut mixed, mut none) = (0, 0, 0, 0, 0);
    for line in text.lines().skip(1).skip(part).step_by(parts) {
        let words: Vec<_> = line.split_whitespace().collect();
        let (a, b, one) = match words[..] {
            [name, a, b] => (vector(name, a)?, vector(name, b)?, true),
            [first, a, second, b] => (vector(first, a)?, vector(second, b)?, false),
            _ => continue,
        };
        let (Some(a), Some(b)) = (a, b) else {
            none += 1;
            continue;
        };
        let found = u32::from(likeness(&own_traits(&a), &own_traits(&b)) >= ALIKE);
        if one {
            same += 1;
            alike += found;
        } else {
            other += 1;
            mixed += found;
        }
    }
    println!("recognised {alike} of {same}, mixed up {mixed} of {other}, no face in {none} pairs");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args[..] {
        [library, models, "plates", folder] => {
            let runtime = Runtime::load(Path::new(library))?;
            plates(
                Plates::open(&runtime, Path::new(models))?,
                Path::new(folder),
            )
        }
        [library, models, "faces", folder, pairs, part, parts] => {
            let runtime = Runtime::load(Path::new(library))?;
            let models = Faces::open(&runtime, Path::new(models))?;
            let (part, parts) = (part.parse()?, parts.parse()?);
            faces(models, Path::new(folder), Path::new(pairs), part, parts)
        }
        _ => bail!("see the comment at the top of the file"),
    }
}
