//! Cuts an object out of a picture and compresses it as JPEG.

use anyhow::{Context, Result};
use events::Area;
use gpu::Colour;
use jpeg_encoder::{ColorType, Encoder};

/// Space around the object, relative to its size.
const MARGIN: f32 = 0.2;
const LONGEST_SIDE: f32 = 320.0;
const QUALITY: u8 = 80;

/// A picture in the memory of the computer, NV12 like on the card.
pub struct Raw {
    pub width: usize,
    pub height: usize,
    pub colour: Colour,
    /// How much wider the picture has to be shown than its pixels suggest.
    /// Substreams are often squeezed from 16:9 to 4:3.
    pub stretch: f32,
    pub data: Vec<u8>,
}

impl Raw {
    /// Brightness and both colour differences at a place given in pixels.
    fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let plane = |start: usize, step: usize, width: usize, height: usize, x: f32, y: f32| {
            let (x, y) = (
                x.clamp(0.0, (width - 1) as f32),
                y.clamp(0.0, (height - 1) as f32),
            );
            let (x0, y0) = (x as usize, y as usize);
            let (fx, fy) = (x.fract(), y.fract());
            let at = |x: usize, y: usize| {
                let (x, y) = (x.min(width - 1), y.min(height - 1));
                let place = start + y * self.width + x * step;
                self.data.get(place).copied().map_or(0.0, f32::from)
            };
            let line = |y| at(x0, y) * (1.0 - fx) + at(x0 + 1, y) * fx;
            line(y0) * (1.0 - fy) + line(y0 + 1) * fy
        };
        let (w, h) = (self.width, self.height);
        let chroma = |shift| {
            plane(
                w * h + shift,
                2,
                w / 2,
                h / 2,
                x / 2.0 - 0.25,
                y / 2.0 - 0.25,
            )
        };
        [plane(0, 1, w, h, x, y), chroma(0), chroma(1)]
    }

    fn rgb(&self, x: f32, y: f32) -> [u8; 3] {
        let [luma, u, v] = self.sample(x, y);
        let c = self.colour;
        let (l, scale) = if c.full_range {
            (luma, 1.0)
        } else {
            ((luma - 16.0) * 255.0 / 219.0, 255.0 / 224.0)
        };
        let (u, v) = ((u - 128.0) * scale, (v - 128.0) * scale);
        let r = l + 2.0 * (1.0 - c.red) * v;
        let b = l + 2.0 * (1.0 - c.blue) * u;
        let g = (l - c.red * r - c.blue * b) / (1.0 - c.red - c.blue);
        [r, g, b].map(|value| value.round().clamp(0.0, 255.0) as u8)
    }
}

/// The part of the picture to show, in pixels: left, top, width, height.
fn cut(raw: &Raw, area: &Area) -> [f32; 4] {
    let (w, h) = (raw.width as f32, raw.height as f32);
    let (margin_x, margin_y) = (area.w * MARGIN, area.h * MARGIN);
    let left = ((area.x - margin_x) * w).clamp(0.0, w - 16.0);
    let top = ((area.y - margin_y) * h).clamp(0.0, h - 16.0);
    let right = ((area.x + area.w + margin_x) * w).clamp(left + 16.0, w);
    let bottom = ((area.y + area.h + margin_y) * h).clamp(top + 16.0, h);
    [left, top, right - left, bottom - top]
}

pub fn jpeg(raw: &Raw, area: &Area) -> Result<Vec<u8>> {
    let [left, top, width, height] = cut(raw, area);
    let shown = width * raw.stretch;
    let scale = (LONGEST_SIDE / shown.max(height)).min(1.0);
    let columns = (shown * scale).round().max(8.0) as u16;
    let rows = (height * scale).round().max(8.0) as u16;
    let mut pixels = Vec::with_capacity(usize::from(columns) * usize::from(rows) * 3);
    for row in 0..rows {
        let y = top + (f32::from(row) + 0.5) * height / f32::from(rows) - 0.5;
        for column in 0..columns {
            let x = left + (f32::from(column) + 0.5) * width / f32::from(columns) - 0.5;
            pixels.extend(raw.rgb(x, y));
        }
    }
    let mut file = Vec::new();
    Encoder::new(&mut file, QUALITY)
        .encode(&pixels, columns, rows, ColorType::Rgb)
        .context("cannot compress a thumbnail")?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(stretch: f32) -> Raw {
        let (width, height) = (640, 480);
        // Grey, with a red square in the middle.
        let mut data = vec![126; width * height * 3 / 2];
        data[width * height..].fill(128);
        for y in 200..280 {
            data[y * width + 280..y * width + 360].fill(81);
        }
        for y in 100..140 {
            let start = width * height + y * width;
            for x in 140..180 {
                data[start + 2 * x] = 90;
                data[start + 2 * x + 1] = 240;
            }
        }
        Raw {
            width,
            height,
            colour: Colour::BT601,
            stretch,
            data,
        }
    }

    #[test]
    fn colours_are_right() {
        let r = raw(1.0);
        assert_eq!(r.rgb(10.0, 10.0), [128, 128, 128]);
        let [red, green, blue] = r.rgb(320.0, 240.0);
        assert!(red > 250 && green < 5 && blue < 5, "{red} {green} {blue}");
    }

    #[test]
    fn the_picture_has_the_shape_of_the_object() {
        let area = Area {
            x: 280.0 / 640.0,
            y: 200.0 / 480.0,
            w: 80.0 / 640.0,
            h: 80.0 / 480.0,
        };
        let size = |file: &[u8]| {
            let at = file.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
            let number = |i: usize| u16::from_be_bytes([file[at + i], file[at + i + 1]]);
            (number(7), number(5))
        };
        assert_eq!(size(&jpeg(&raw(1.0), &area).unwrap()), (112, 112));
        assert_eq!(size(&jpeg(&raw(4.0 / 3.0), &area).unwrap()), (149, 112));
        let all = Area {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        assert_eq!(size(&jpeg(&raw(1.0), &all).unwrap()), (320, 240));
        // Something tiny in the corner still gives a picture.
        let corner = Area {
            x: 0.999,
            y: 0.999,
            w: 0.001,
            h: 0.001,
        };
        assert_eq!(size(&jpeg(&raw(1.0), &corner).unwrap()), (16, 16));
    }
}
