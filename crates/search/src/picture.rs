//! From a JPEG to the numbers the model expects.

use anyhow::{Result, anyhow, ensure};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// Thumbnails have 320 pixels at most.
const LARGEST: usize = 4096;

/// For each new place the first old one and the weights of it and the
/// following. When the picture gets smaller, all old pixels contribute.
fn weights(old: usize, new: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = old as f32 / new as f32;
    let reach = scale.max(1.0);
    (0..new)
        .map(|i| {
            let centre = (i as f32 + 0.5) * scale;
            let first = (centre - reach + 0.5).max(0.0) as usize;
            let last = ((centre + reach + 0.5) as usize).min(old);
            let weight = |x: usize| (1.0 - ((x as f32 + 0.5 - centre) / reach).abs()).max(0.0);
            let mut row: Vec<f32> = (first..last.max(first + 1)).map(weight).collect();
            let sum: f32 = row.iter().sum();
            if sum > 0.0 {
                row.iter_mut().for_each(|w| *w /= sum);
            }
            (first, row)
        })
        .collect()
}

/// Width, height and the red, green and blue of all pixels.
pub fn decode(jpeg: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(LARGEST)
        .set_max_height(LARGEST);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let pixels = decoder
        .decode()
        .map_err(|e| anyhow!("cannot read a picture: {e}"))?;
    let (width, height) = decoder
        .dimensions()
        .ok_or_else(|| anyhow!("a picture without a size"))?;
    ensure!(
        width > 0 && height > 0 && pixels.len() == width * height * 3,
        "a picture of an unexpected kind"
    );
    Ok((width, height, pixels))
}

/// Squeezes the picture into a square, as the model was trained. The result has
/// all red numbers first, then green and blue.
pub fn prepare(jpeg: &[u8], size: usize, mean: [f32; 3], deviation: [f32; 3]) -> Result<Vec<f32>> {
    let (width, height, pixels) = decode(jpeg)?;
    let across = weights(width, size);
    let down = weights(height, size);
    // First narrower, then lower.
    let mut narrow = vec![0.0_f32; size * height * 3];
    for (line, out) in pixels
        .chunks_exact(width * 3)
        .zip(narrow.chunks_exact_mut(size * 3))
    {
        for ((first, row), out) in across.iter().zip(out.as_chunks_mut::<3>().0) {
            for (pixel, weight) in line[first * 3..].as_chunks::<3>().0.iter().zip(row) {
                for (o, p) in out.iter_mut().zip(pixel) {
                    *o += f32::from(*p) * weight;
                }
            }
        }
    }
    let mut result = vec![0.0; size * size * 3];
    for (y, (first, row)) in down.iter().enumerate() {
        for (line, weight) in narrow[first * size * 3..].chunks_exact(size * 3).zip(row) {
            for (x, pixel) in line.as_chunks::<3>().0.iter().enumerate() {
                for (colour, value) in pixel.iter().enumerate() {
                    result[(colour * size + y) * size + x] += value * weight;
                }
            }
        }
    }
    for (plane, (mean, deviation)) in result
        .chunks_exact_mut(size * size)
        .zip(mean.iter().zip(deviation))
    {
        for value in plane {
            *value = (*value / 255.0 - mean) / deviation;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use jpeg_encoder::{ColorType, Encoder};

    use super::*;

    fn jpeg(width: usize, height: usize, colour: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                pixels.extend(colour(x, y));
            }
        }
        let mut file = Vec::new();
        Encoder::new(&mut file, 95)
            .encode(&pixels, width as u16, height as u16, ColorType::Rgb)
            .unwrap();
        file
    }

    #[test]
    fn colours_and_places_stay_where_they_belong() {
        // Red on the left, blue on the right.
        let file = jpeg(
            320,
            240,
            |x, _| {
                if x < 160 { [250, 0, 0] } else { [0, 0, 250] }
            },
        );
        let size = 64;
        let numbers = prepare(&file, size, [0.5; 3], [0.5; 3]).unwrap();
        assert_eq!(numbers.len(), size * size * 3);
        let at = |colour: usize, x: usize, y: usize| numbers[(colour * size + y) * size + x];
        for y in [0, 31, 63] {
            assert!(at(0, 5, y) > 0.85 && at(2, 5, y) < -0.85);
            assert!(at(0, 58, y) < -0.85 && at(2, 58, y) > 0.85);
            assert!(at(1, 5, y) < -0.85);
        }
    }

    #[test]
    fn every_size_is_stretched_evenly() {
        for (old, new) in [(320, 224), (100, 224), (8, 224), (224, 224), (1000, 3)] {
            for (first, row) in weights(old, new) {
                assert!(first + row.len() <= old, "{old} to {new}");
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4);
            }
        }
        // Halving takes the neighbours too, as the training did.
        let half = &weights(8, 4)[1];
        assert_eq!(half.0, 1);
        let expected = [0.125, 0.375, 0.375, 0.125];
        assert!(
            half.1
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-6)
        );
    }

    #[test]
    fn broken_files_are_refused() {
        let file = jpeg(64, 48, |_, _| [9, 9, 9]);
        assert!(prepare(b"no picture", 64, [0.5; 3], [0.5; 3]).is_err());
        assert!(prepare(&file[..40], 64, [0.5; 3], [0.5; 3]).is_err());
        assert!(prepare(&[], 64, [0.5; 3], [0.5; 3]).is_err());
    }
}
