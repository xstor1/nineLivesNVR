//! Cuts an object out of a picture and compresses it as JPEG.

use anyhow::{Context, Result};
use events::Area;
use gpu::{Colour, Image};
use jpeg_encoder::{ColorType, Encoder};
use recognise::{Photo, Scene};

/// Space around the object, relative to its size.
const MARGIN: f32 = 0.15;
/// Width of a thumbnail on the screen relative to its height.
const SHAPE: f32 = 4.0 / 3.0;
/// Something small and far away needs its surroundings to be recognised.
const LEAST_HEIGHT: f32 = 120.0;
/// The same in a large picture, as a share of it.
const LEAST_SHARE: f32 = 0.25;
const LONGEST_SIDE: f32 = 320.0;
/// Of a picture for the language model. What is on it decides, so it may be larger.
const LONGEST_CLOSE: f32 = 640.0;
/// Space around the object where only the object matters.
const CLOSE_MARGIN: f32 = 0.12;
const QUALITY: u8 = 80;
/// Of faces and plates, which are looked at again.
const CLOSE_QUALITY: u8 = 92;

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
    pub fn of(image: &Image, stretch: f32) -> Result<Self> {
        Ok(Self {
            width: image.width,
            height: image.height,
            colour: image.colour,
            stretch,
            data: image.download()?,
        })
    }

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

    fn rgb(&self, [luma, u, v]: [f32; 3]) -> [u8; 3] {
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

/// The part of the picture to show, in pixels: left, top, width, height. It has
/// the shape of [`SHAPE`] on the screen as far as the picture allows, so that
/// something of the surroundings can be seen and all thumbnails fit the same frame.
fn cut(raw: &Raw, area: &Area) -> [f32; 4] {
    let (w, h) = (raw.width as f32, raw.height as f32);
    let object = [area.w * w * raw.stretch, area.h * h].map(|size| size * (1.0 + 2.0 * MARGIN));
    let height = object[1]
        .max(object[0] / SHAPE)
        .max(LEAST_HEIGHT.max(h * LEAST_SHARE))
        .min(h);
    let width = (height * SHAPE / raw.stretch).min(w);
    let place = |start: f32, size: f32, whole: f32, part: f32| {
        ((start + size / 2.0) * whole - part / 2.0).clamp(0.0, whole - part)
    };
    [
        place(area.x, area.w, w, width),
        place(area.y, area.h, h, height),
        width,
        height,
    ]
}

pub fn jpeg(raw: &Raw, area: &Area) -> Result<Vec<u8>> {
    compress(raw, cut(raw, area), LONGEST_SIDE)
}

/// Large pictures of the object alone and of what is around it.
pub fn close(raw: &Raw, area: &Area) -> Result<[Vec<u8>; 2]> {
    let (w, h) = (raw.width as f32, raw.height as f32);
    let side = |start: f32, size: f32, whole: f32| {
        let from = ((start - size * CLOSE_MARGIN) * whole).clamp(0.0, whole);
        let to = ((start + size * (1.0 + CLOSE_MARGIN)) * whole).clamp(0.0, whole);
        (from, (to - from).max(1.0))
    };
    let (left, width) = side(area.x, area.w, w);
    let (top, height) = side(area.y, area.h, h);
    Ok([
        compress(raw, [left, top, width, height], LONGEST_CLOSE)?,
        compress(raw, cut(raw, area), LONGEST_CLOSE)?,
    ])
}

/// Everything the camera sees, in its own shape.
pub fn whole(raw: &Raw, longest: f32) -> Result<Vec<u8>> {
    let all = [0.0, 0.0, raw.width as f32, raw.height as f32];
    compress(raw, all, longest)
}

pub fn scene(raw: &Raw) -> Result<Vec<u8>> {
    whole(raw, LONGEST_SIDE)
}

/// The object with some space around it, relative to its size, for looking closely.
/// `others` are objects that may be on the same part of the picture.
pub fn part(raw: &Raw, area: &Area, others: &[Area], margin: f32, longest: f32) -> Result<Scene> {
    let (w, h) = (raw.width as f32, raw.height as f32);
    let side = |start: f32, size: f32, whole: f32| {
        let from = ((start - size * margin) * whole).clamp(0.0, whole - 1.0);
        let to = ((start + size * (1.0 + margin)) * whole).clamp(from + 1.0, whole);
        (from, to - from)
    };
    let (left, width) = side(area.x, area.w, w);
    let (top, height) = side(area.y, area.h, h);
    let (columns, rows, pixels) = pixels(raw, [left, top, width, height], longest);
    let (across, down) = (f32::from(columns) / width, f32::from(rows) / height);
    let place = |a: &Area| {
        [
            (a.x * w - left) * across,
            (a.y * h - top) * down,
            a.w * w * across,
            a.h * h * down,
        ]
    };
    Ok(Scene {
        photo: Photo::new(columns.into(), rows.into(), pixels)?,
        object: place(area),
        others: others.iter().map(place).collect(),
    })
}

pub fn photo_jpeg(photo: &Photo) -> Result<Vec<u8>> {
    let (width, height) = (u16::try_from(photo.width)?, u16::try_from(photo.height)?);
    encode(&photo.pixels, width, height, CLOSE_QUALITY)
}

fn encode(pixels: &[u8], columns: u16, rows: u16, quality: u8) -> Result<Vec<u8>> {
    let mut file = Vec::new();
    Encoder::new(&mut file, quality)
        .encode(pixels, columns, rows, ColorType::Rgb)
        .context("cannot compress a picture")?;
    Ok(file)
}

fn compress(raw: &Raw, area: [f32; 4], longest: f32) -> Result<Vec<u8>> {
    let (columns, rows, pixels) = pixels(raw, area, longest);
    encode(&pixels, columns, rows, QUALITY)
}

/// A part of the picture in red, green and blue, not larger than it was.
fn pixels(raw: &Raw, [left, top, width, height]: [f32; 4], longest: f32) -> (u16, u16, Vec<u8>) {
    let shown = width * raw.stretch;
    let scale = (longest / shown.max(height)).min(1.0);
    let columns = (shown * scale).round().max(8.0) as u16;
    let rows = (height * scale).round().max(8.0) as u16;
    let mut pixels = Vec::with_capacity(usize::from(columns) * usize::from(rows) * 3);
    // Several places for each point, otherwise fine patterns begin to flicker.
    let fine = (1.0 / scale).ceil().clamp(1.0, 8.0) as u16;
    let count = f32::from(fine * fine);
    let place = |start: f32, size: f32, points: u16, number: u16, part: u16| {
        let part = (f32::from(part) + 0.5) / f32::from(fine);
        start + (f32::from(number) + part) * size / f32::from(points) - 0.5
    };
    for row in 0..rows {
        for column in 0..columns {
            let mut sum = [0.0; 3];
            for i in 0..fine {
                let y = place(top, height, rows, row, i);
                for j in 0..fine {
                    let x = place(left, width, columns, column, j);
                    for (sum, value) in sum.iter_mut().zip(raw.sample(x, y)) {
                        *sum += value;
                    }
                }
            }
            pixels.extend(raw.rgb(sum.map(|s| s / count)));
        }
    }
    (columns, rows, pixels)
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
        assert_eq!(r.rgb(r.sample(10.0, 10.0)), [128, 128, 128]);
        let [red, green, blue] = r.rgb(r.sample(320.0, 240.0));
        assert!(red > 250 && green < 5 && blue < 5, "{red} {green} {blue}");
    }

    fn size(file: &[u8]) -> (u16, u16) {
        let at = file.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let number = |i: usize| u16::from_be_bytes([file[at + i], file[at + i + 1]]);
        (number(7), number(5))
    }

    #[test]
    fn thumbnails_have_one_shape_and_show_the_object() {
        let area = |x, y, w, h| Area { x, y, w, h };
        assert_eq!(size(&scene(&raw(1.0)).unwrap()), (320, 240));
        assert_eq!(size(&scene(&raw(4.0 / 3.0)).unwrap()), (320, 180));
        for (stretch, area, expected) in [
            (1.0, area(0.4, 0.2, 0.1, 0.5), (320, 240)),
            (4.0 / 3.0, area(0.4, 0.2, 0.1, 0.5), (320, 240)),
            (1.0, area(0.1, 0.4, 0.7, 0.1), (320, 240)),
            // Something tiny in the corner.
            (1.0, area(0.999, 0.999, 0.001, 0.001), (160, 120)),
            (1.0, area(0.0, 0.0, 1.0, 1.0), (320, 240)),
        ] {
            let raw = raw(stretch);
            assert_eq!(size(&jpeg(&raw, &area).unwrap()), expected);
            let [left, top, width, height] = cut(&raw, &area);
            let (w, h) = (raw.width as f32, raw.height as f32);
            assert!(left <= area.x * w && left + width >= (area.x + area.w) * w - 0.01);
            assert!(top <= area.y * h && top + height >= (area.y + area.h) * h - 0.01);
            assert!(left >= 0.0 && top >= 0.0 && left + width <= w && top + height <= h);
        }
    }

    #[test]
    fn parts_for_the_models_keep_their_size() {
        let raw = raw(1.0);
        let area = |x, y, w, h| Area { x, y, w, h };
        // The red square alone.
        let square = area(0.4375, 200.0 / 480.0, 0.125, 1.0 / 6.0);
        let photo = part(&raw, &square, &[], 0.0, 999.0).unwrap().photo;
        assert_eq!((photo.width, photo.height), (80, 80));
        // With space around it, the places are known in its pixels.
        let other = area(0.5, 200.0 / 480.0, 0.125, 1.0 / 6.0);
        let scene = part(&raw, &square, &[other], 0.5, 80.0).unwrap();
        assert_eq!((scene.photo.width, scene.photo.height), (80, 80));
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        assert!(near(scene.object, [20.0, 20.0, 40.0, 40.0]));
        assert!(near(scene.others[0], [40.0, 20.0, 40.0, 40.0]));
        let middle = 3 * (40 * 80 + 40);
        assert!(photo.pixels[middle] > 240 && photo.pixels[middle + 1] < 20);
        assert_eq!(
            part(&raw, &area(0.0, 0.0, 1.0, 1.0), &[], 0.1, 320.0)
                .unwrap()
                .photo
                .width,
            320
        );
        let corner = part(&raw, &area(1.0, 1.0, 0.0, 0.0), &[], 0.1, 320.0).unwrap();
        assert!(size(&photo_jpeg(&corner.photo).unwrap()).0 >= 8);
    }

    #[test]
    fn a_close_picture_shows_the_object_and_the_other_its_surroundings() {
        let raw = raw(1.0);
        let area = Area {
            x: 0.4375,
            y: 200.0 / 480.0,
            w: 0.125,
            h: 80.0 / 480.0,
        };
        let [object, around] = close(&raw, &area).unwrap();
        assert_eq!(size(&object), (99, 99));
        assert_eq!(size(&around), (160, 120));
        // At the edge there is less to show, and nothing breaks.
        let corner = Area {
            x: 0.95,
            y: 0.9,
            w: 0.2,
            h: 0.2,
        };
        assert_eq!(size(&close(&raw, &corner).unwrap()[0]), (47, 60));
        assert!(close(&raw, &Area::default()).is_ok());
    }
}
