//! How fast something drives through a zone, where somebody has measured the ground.
//!
//! Four corners, of the zone or of a scale beside it, are a rectangle on the road. That says
//! where on the road each point of the picture is, so the speed is right far away and close
//! to the camera.

use std::collections::VecDeque;

use config::Zone;
use events::{Area, Speed};

/// The fastest part this long counts. In less time a trembling box looks like speed.
const WINDOW_MS: i64 = 1_500;
/// Who is through sooner is measured over the whole way, if it took this long at least.
const SHORTEST_MS: i64 = 400;
const FEWEST: usize = 3;
/// After such a gap nobody knows whether it is the same way.
const GAP_MS: i64 = 1_000;
/// Slower is a box that trembles around a parked car.
const SLOWEST_KMH: f64 = 4.0;
/// Faster is a mistake.
const FASTEST_KMH: f64 = 300.0;
/// So far the places may be from an even way, relative to its length. More means that the
/// box jumped, for example because a part was hidden.
const UNEVEN: f64 = 0.15;
/// Closer to the edge of the picture a part of the object may be cut off.
const EDGE: f32 = 0.005;

/// From the picture to metres on the road, a projective map.
#[derive(Debug, Clone)]
struct Road {
    map: [[f64; 3]; 3],
    size: [f64; 2],
    /// On which side of the horizon the rectangle is.
    side: f64,
}

impl Road {
    /// `None` unless there are four corners with measured sides.
    fn new(zone: &Zone) -> Option<Self> {
        let (corners, size) = zone.measured()?;
        let size = size.map(f64::from);
        let corners: [[f32; 2]; 4] = corners.0.as_slice().try_into().ok()?;
        let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = corners.map(|p| p.map(f64::from));
        // From a square to the corners (Heckbert 1989), and then the way back.
        let (dx1, dx2, sx) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
        let (dy1, dy2, sy) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
        let den = dx1 * dy2 - dx2 * dy1;
        let g = (sx * dy2 - dx2 * sy) / den;
        let h = (dx1 * sy - sx * dy1) / den;
        let (a, b, c) = (x1 - x0 + g * x1, x3 - x0 + h * x3, x0);
        let (d, e, f) = (y1 - y0 + g * y1, y3 - y0 + h * y3, y0);
        let map = [
            [e - f * h, c * h - b, b * f - c * e],
            [f * g - d, a - c * g, c * d - a * f],
            [d * h - e * g, b * g - a * h, a * e - b * d],
        ];
        let sane = map.iter().flatten().all(|v| v.is_finite());
        let [_, _, [a, b, c]] = map;
        let side = (a * x0 + b * y0 + c).signum();
        sane.then_some(Self { map, size, side })
    }

    /// `None` at the horizon and above it, where there is no road. A zone can reach further
    /// than the scale in it.
    fn metres(&self, x: f64, y: f64) -> Option<[f64; 2]> {
        let [u, v, w] = self.map.map(|[a, b, c]| a * x + b * y + c);
        (w * self.side > 0.0).then(|| [u / w * self.size[0], v / w * self.size[1]])
    }
}

#[derive(Debug, Clone, Copy)]
struct Step {
    ms: i64,
    at: [f64; 2],
}

/// The way of one object through one zone.
#[derive(Debug, Clone)]
pub struct Pace {
    zone: String,
    road: Road,
    /// Not older than the window, except for the first.
    steps: VecDeque<Step>,
    /// This way was long enough to be measured already.
    measured: bool,
}

impl Pace {
    /// One for each zone that is measured.
    pub fn all(zones: &[Zone]) -> Vec<Self> {
        let new = |zone: &Zone| {
            Some(Self {
                zone: zone.name.clone(),
                road: Road::new(zone)?,
                steps: VecDeque::new(),
                measured: false,
            })
        };
        zones.iter().filter_map(new).collect()
    }

    pub fn is_of(&self, zone: &Zone) -> bool {
        self.zone == zone.name
    }

    /// Returns a speed as soon as one is known.
    pub fn see(&mut self, area: &Area, inside: bool, ms: i64) -> Option<Speed> {
        let cut = area.x < EDGE || area.x + area.w > 1.0 - EDGE || area.y + area.h > 1.0 - EDGE;
        if !inside || cut {
            return self.leave();
        }
        let (x, y) = (f64::from(area.x + area.w / 2.0), f64::from(area.y + area.h));
        let Some(at) = self.road.metres(x, y) else {
            return self.leave();
        };
        let gap = |last: &Step| !(1..=GAP_MS).contains(&(ms - last.ms));
        let before = self.steps.back().is_some_and(gap).then(|| self.leave());
        self.steps.push_back(Step { ms, at });
        // The first that is old enough stays, so that the window is full.
        while self.steps.get(1).is_some_and(|s| ms - s.ms >= WINDOW_MS) {
            self.steps.pop_front();
        }
        let full = self.steps.front().is_some_and(|s| ms - s.ms >= WINDOW_MS);
        self.measured |= full;
        let now = full.then(|| self.speed()).flatten();
        faster(before.flatten(), now)
    }

    /// It is out of the zone or out of sight.
    pub fn leave(&mut self) -> Option<Speed> {
        let short = !std::mem::take(&mut self.measured);
        let speed = short.then(|| self.speed()).flatten();
        self.steps.clear();
        speed
    }

    /// Of a line through all places, because each of them trembles.
    fn speed(&self) -> Option<Speed> {
        let (first, last) = (self.steps.front()?, self.steps.back()?);
        if self.steps.len() < FEWEST || last.ms - first.ms < SHORTEST_MS {
            return None;
        }
        let many = self.steps.len() as f64;
        let time = |s: &Step| (s.ms - first.ms) as f64 / 1000.0;
        let mean = |of: &dyn Fn(&Step) -> f64| self.steps.iter().map(of).sum::<f64>() / many;
        let middle = mean(&time);
        let spread = mean(&|s| (time(s) - middle).powi(2));
        let mut squares = 0.0;
        let per_s = [0, 1].map(|i| {
            let centre = mean(&|s| s.at[i]);
            let slope = mean(&|s| (time(s) - middle) * (s.at[i] - centre)) / spread;
            squares += mean(&|s| (s.at[i] - centre - slope * (time(s) - middle)).powi(2));
            slope
        });
        let metres_per_s = per_s[0].hypot(per_s[1]);
        let way = metres_per_s * time(last);
        let kmh = metres_per_s * 3.6;
        let good = (SLOWEST_KMH..=FASTEST_KMH).contains(&kmh) && squares.sqrt() <= UNEVEN * way;
        good.then(|| Speed {
            kmh: (kmh * 10.0).round() / 10.0,
            zone: self.zone.clone(),
        })
    }
}

pub fn faster(a: Option<Speed>, b: Option<Speed>) -> Option<Speed> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.kmh > a.kmh { b } else { a }),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use config::Polygon;

    use super::*;

    /// A camera five metres above a road that looks down on it, 16:9. `along` is away from
    /// the camera, `across` to the right, both in metres.
    fn seen(across: f64, along: f64) -> [f32; 2] {
        let (height, tilt, focal) = (5.0, 0.35_f64, 1.1);
        let depth = along * tilt.cos() + height * tilt.sin();
        let down = height * tilt.cos() - along * tilt.sin();
        let (x, y) = (focal * across / depth, focal * down / depth);
        [(0.5 + x) as f32, (0.5 + y * 16.0 / 9.0) as f32]
    }

    /// The part of a road from 10 to 30 m away, 6 m wide.
    fn zone() -> Zone {
        let corners = [(-3.0, 10.0), (3.0, 10.0), (3.0, 30.0), (-3.0, 30.0)];
        Zone {
            name: "road".into(),
            area: Polygon(corners.map(|(x, y)| seen(x, y)).to_vec()),
            stay_s: 0.0,
            size_m: Some([6.0, 20.0]),
            scale: None,
        }
    }

    /// The same road with a shape of its own, and a rectangle of 2 x 4 m in the middle of it.
    fn odd_zone() -> Zone {
        let shape = [
            (-3.0, 10.0),
            (0.0, 9.0),
            (3.5, 11.0),
            (3.0, 30.0),
            (0.0, 27.0),
            (-3.0, 30.0),
        ];
        let scale = [(-1.0, 14.0), (1.0, 14.0), (1.0, 18.0), (-1.0, 18.0)];
        Zone {
            area: Polygon(shape.map(|(x, y)| seen(x, y)).to_vec()),
            size_m: Some([2.0, 4.0]),
            scale: Some(Polygon(scale.map(|(x, y)| seen(x, y)).to_vec())),
            ..zone()
        }
    }

    /// Drives with `kmh` away from the camera, or towards it, and somewhat to the side.
    /// The box trembles by a part of its size.
    fn drive(kmh: f64, every_ms: i64, tremble: f64) -> Option<Speed> {
        drive_in(&zone(), kmh, every_ms, tremble)
    }

    fn drive_in(zone: &Zone, kmh: f64, every_ms: i64, tremble: f64) -> Option<Speed> {
        let mut pace = Pace::all(std::slice::from_ref(zone)).remove(0);
        let mut found = None;
        for i in 0..200_i64 {
            let way = kmh / 3.6 * (i * every_ms) as f64 / 1000.0;
            let along = if kmh > 0.0 { 5.0 + way } else { 40.0 + way };
            if !(4.0..45.0).contains(&along) {
                break;
            }
            let [x, y] = seen(-1.5 + along / 20.0, along);
            let size = f64::from(seen(1.0, along)[0] - seen(-1.0, along)[0]);
            let shake = (tremble * size * [0.0, 1.0, -1.0, 0.5, -0.7][i as usize % 5]) as f32;
            let (w, h) = (size as f32, size as f32);
            let (x, y) = (x + shake, y + shake);
            let area = Area {
                x: x - w / 2.0,
                y: y - h,
                w,
                h,
            };
            let inside = zone.area.contains(x, y);
            found = faster(found, pace.see(&area, inside, 1000 + i * every_ms));
        }
        faster(found, pace.leave())
    }

    #[test]
    fn corners_are_where_they_were_measured() {
        let road = Road::new(&zone()).unwrap();
        for ((across, along), wanted) in [
            ((-3.0, 10.0), [0.0, 0.0]),
            ((3.0, 10.0), [6.0, 0.0]),
            ((3.0, 30.0), [6.0, 20.0]),
            ((0.0, 20.0), [3.0, 10.0]),
        ] {
            let [x, y] = seen(across, along).map(f64::from);
            let at = road.metres(x, y).unwrap();
            let off = (at[0] - wanted[0]).hypot(at[1] - wanted[1]);
            assert!(off < 0.01, "{at:?} instead of {wanted:?}");
        }
    }

    #[test]
    fn speed_is_right_near_and_far() {
        for kmh in [10.0, 30.0, 50.0, 90.0, -30.0, -50.0] {
            let speed = drive(kmh, 200, 0.0).unwrap();
            // It also goes one metre to the side on twenty.
            let real = kmh.abs() * 1.0_f64.hypot(0.05);
            let off = speed.kmh - real;
            assert!(off.abs() < 0.2, "{speed:?} at {real}");
            assert_eq!(speed.zone, "road");
        }
    }

    #[test]
    fn a_scale_measures_a_zone_of_any_shape() {
        let zone = odd_zone();
        assert_ne!(zone.area.0.len(), 4);
        for kmh in [10.0, 30.0, 50.0, -30.0, -50.0] {
            let speed = drive_in(&zone, kmh, 200, 0.0).unwrap();
            let real = kmh.abs() * 1.0_f64.hypot(0.05);
            assert!((speed.kmh - real).abs() < 0.3, "{speed:?} at {real}");
            let trembling = drive_in(&zone, kmh, 200, 0.03).unwrap();
            let off = trembling.kmh / kmh.abs() - 1.0;
            assert!(off.abs() < 0.2, "{trembling:?} at {kmh}");
        }
        // Also if the zone itself has four corners.
        let both = Zone {
            area: super::tests::zone().area,
            ..zone
        };
        assert!((drive_in(&both, 30.0, 200, 0.0).unwrap().kmh - 30.0).abs() < 0.3);
    }

    #[test]
    fn above_the_horizon_there_is_no_road() {
        // Its sides meet at a height of 0.45.
        let scale = vec![[0.4, 0.6], [0.6, 0.6], [0.8, 0.9], [0.2, 0.9]];
        let zone = Zone {
            scale: Some(Polygon(scale)),
            ..odd_zone()
        };
        let road = Road::new(&zone).unwrap();
        assert!(road.metres(0.5, 0.46).is_some());
        assert_eq!(road.metres(0.5, 0.44), None);
        let mut pace = Pace::all(&[zone]).remove(0);
        for i in 0..20 {
            // Its feet are in the sky, moving sideways.
            let area = Area {
                x: 0.2 + i as f32 * 0.02,
                y: 0.2,
                w: 0.02,
                h: 0.1,
            };
            assert_eq!(pace.see(&area, true, i * 200), None);
        }
        assert_eq!(pace.leave(), None);
    }

    #[test]
    fn a_trembling_box_changes_little() {
        for kmh in [20.0, 30.0, 50.0, -50.0, 70.0] {
            let speed = drive(kmh, 200, 0.03).unwrap();
            let off = speed.kmh / kmh.abs() - 1.0;
            assert!(off.abs() < 0.1, "{speed:?} at {kmh}");
        }
        // A parked car trembles as well.
        assert_eq!(drive(0.001, 200, 0.03), None);
    }

    #[test]
    fn what_cannot_be_measured_has_no_speed() {
        // Two pictures inside say little.
        assert_eq!(drive(220.0, 200, 0.0), None);
        assert_eq!(drive(30.0, 1500, 0.0), None);
        let zone = zone();
        let mut pace = Pace::all(std::slice::from_ref(&zone)).remove(0);
        // Half of it is hidden for a moment, so the box ends elsewhere.
        for (i, along) in [12.0, 12.2, 19.0, 12.6, 12.8, 13.0].into_iter().enumerate() {
            let [x, y] = seen(0.0, along);
            let area = Area {
                x: x - 0.05,
                y: y - 0.1,
                w: 0.1,
                h: 0.1,
            };
            assert_eq!(pace.see(&area, true, i as i64 * 200), None);
        }
        assert_eq!(pace.leave(), None);
        assert!(
            Pace::all(&[Zone {
                size_m: None,
                ..zone.clone()
            }])
            .is_empty()
        );
    }

    #[test]
    fn a_box_at_the_edge_of_the_picture_is_not_measured() {
        let mut pace = Pace::all(&[zone()]).remove(0);
        for i in 0..20 {
            // It comes in slowly from the left, but only its right side moves.
            let area = Area {
                x: 0.0,
                y: 0.5,
                w: 0.1 + i as f32 * 0.01,
                h: 0.2,
            };
            assert_eq!(pace.see(&area, true, i * 200), None);
        }
        assert_eq!(pace.leave(), None);
    }
}
