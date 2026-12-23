//! A picture in the memory of the computer, and parts of it in other sizes.

use anyhow::{Result, ensure};

/// Red, green and blue of each pixel, line by line.
#[derive(Clone)]
pub struct Photo {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// A picture of one object, with everything that is on it.
pub struct Scene {
    pub photo: Photo,
    /// Left, top, width and height of the object in pixels.
    pub object: [f32; 4],
    /// Other objects of the same kind, whose faces and plates do not count.
    pub others: Vec<[f32; 4]>,
}

impl Scene {
    /// Whether something at this place belongs to the object and to no other one.
    /// `at` says whether it can belong to an object at that place.
    pub(crate) fn owns(&self, area: [f32; 4], at: impl Fn([f32; 2], [f32; 4]) -> bool) -> bool {
        let middle = [area[0] + area[2] / 2.0, area[1] + area[3] / 2.0];
        at(middle, self.object) && !self.others.iter().any(|o| at(middle, *o))
    }
}

/// Where a point is within an area, from 0 to 1 in both directions.
pub(crate) fn within([x, y]: [f32; 2], area: [f32; 4]) -> [f32; 2] {
    let place = |at: f32, start: f32, size: f32| (at - start) / size.max(1.0);
    [place(x, area[0], area[2]), place(y, area[1], area[3])]
}

/// Places for one new pixel, at most in each direction.
const FINEST: usize = 8;

impl Photo {
    pub fn new(width: usize, height: usize, pixels: Vec<u8>) -> Result<Self> {
        ensure!(
            width > 0 && height > 0 && pixels.len() == width * height * 3,
            "a picture of an unexpected size"
        );
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn from_jpeg(file: &[u8]) -> Result<Self> {
        let (width, height, pixels) = search::decode(file)?;
        Self::new(width, height, pixels)
    }

    /// The colour at a place between pixels. Outside it is black, as the models
    /// have learned it.
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (left, top) = (x.floor(), y.floor());
        let (right, down) = (x - left, y - top);
        let mut sum = [0.0; 3];
        for (dy, down) in [(0, 1.0 - down), (1, down)] {
            for (dx, right) in [(0, 1.0 - right), (1, right)] {
                let (x, y) = (left as i64 + dx, top as i64 + dy);
                let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                    continue;
                };
                if x >= self.width || y >= self.height {
                    continue;
                }
                let start = (y * self.width + x) * 3;
                let Some(pixel) = self.pixels.get(start..start + 3) else {
                    continue;
                };
                for (sum, value) in sum.iter_mut().zip(pixel) {
                    *sum += f32::from(*value) * right * down;
                }
            }
        }
        sum
    }

    /// A new picture. Its pixel (x, y) shows the place `[a, b, c, d, e, f]` of this one:
    /// `a x + b y + c` across and `d x + e y + f` down.
    pub fn turned(&self, m: [f32; 6], width: usize, height: usize) -> Vec<[f32; 3]> {
        // When it gets smaller, all pixels contribute. Otherwise fine lines, such as
        // those of letters, would be lost by chance.
        let step = |a: f32, b: f32| (a.hypot(b).ceil().max(1.0) as usize).min(FINEST);
        let (across, down) = (step(m[0], m[3]), step(m[1], m[4]));
        let share = 1.0 / (across * down) as f32;
        let mut result = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0; 3];
                for i in 0..down {
                    for j in 0..across {
                        let x = x as f32 + (j as f32 + 0.5) / across as f32 - 0.5;
                        let y = y as f32 + (i as f32 + 0.5) / down as f32 - 0.5;
                        let place = self.at(m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
                        for (sum, value) in sum.iter_mut().zip(place) {
                            *sum += value * share;
                        }
                    }
                }
                result.push(sum);
            }
        }
        result
    }

    /// The part `[left, top, width, height]` in another size.
    pub fn part(&self, area: [f32; 4], width: usize, height: usize) -> Vec<[f32; 3]> {
        let (across, down) = (area[2] / width as f32, area[3] / height as f32);
        let start = |start: f32, step: f32| start + step / 2.0 - 0.5;
        let m = [
            across,
            0.0,
            start(area[0], across),
            0.0,
            down,
            start(area[1], down),
        ];
        self.turned(m, width, height)
    }

    /// The same part as a picture, not larger than it was.
    pub fn cut(&self, area: [f32; 4], longest: usize) -> Self {
        let scale = (longest as f32 / area[2].max(area[3]).max(1.0)).min(1.0);
        let side = |size: f32| (size * scale).round().max(8.0) as usize;
        let (width, height) = (side(area[2]), side(area[3]));
        let pixels = self.part(area, width, height);
        let pixels = pixels.iter().flatten().map(|v| v.round() as u8).collect();
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// All red numbers first, then green and blue, as most models want them.
pub fn planes(pixels: &[[f32; 3]], order: [usize; 3]) -> Vec<f32> {
    let plane = |colour: usize| pixels.iter().map(move |p| p[colour]);
    order.into_iter().flat_map(plane).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Brightness grows to the right, red also downwards.
    fn slope() -> Photo {
        let mut pixels = Vec::new();
        for y in 0..40_u8 {
            for x in 0..60_u8 {
                pixels.extend([x + 2 * y, x, 7]);
            }
        }
        Photo::new(60, 40, pixels).unwrap()
    }

    #[test]
    fn parts_show_the_right_place() {
        let photo = slope();
        // The same size changes nothing.
        let same = photo.part([10.0, 5.0, 4.0, 3.0], 4, 3);
        assert_eq!(same[0], [20.0, 10.0, 7.0]);
        assert_eq!(same[11], [13.0 + 14.0, 13.0, 7.0]);
        // Half the size takes the middle between pixels.
        let half = photo.part([10.0, 6.0, 20.0, 10.0], 10, 5);
        assert!((half[0][1] - 10.5).abs() < 1e-3, "{:?}", half[0]);
        assert!((half[0][0] - (10.5 + 13.0)).abs() < 1e-3, "{:?}", half[0]);
        let picture = photo.cut([0.0, 0.0, 60.0, 40.0], 30);
        assert_eq!((picture.width, picture.height), (30, 20));
        assert_eq!(photo.cut([0.0, 0.0, 20.0, 10.0], 30).width, 20);
        // Beyond the edge there is nothing.
        assert_eq!(photo.part([100.0, 0.0, 5.0, 5.0], 5, 5)[0], [0.0; 3]);
        assert!(Photo::new(2, 2, vec![0; 11]).is_err());
    }

    #[test]
    fn colours_come_in_the_wanted_order() {
        let pixels = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]];
        assert_eq!(planes(&pixels, [0, 1, 2]), [1.0, 4.0, 2.0, 5.0, 3.0, 6.0]);
        assert_eq!(planes(&pixels, [2, 1, 0]), [3.0, 6.0, 2.0, 5.0, 1.0, 4.0]);
    }
}
