//! What to look for in the pictures and where.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Object {
    Person,
    Car,
    Bicycle,
    Motorcycle,
    Dog,
    Cat,
    Truck,
    Bus,
    Bird,
    Horse,
    Cow,
    Sheep,
    Bear,
}

impl Object {
    pub const ALL: [Self; 13] = [
        Self::Person,
        Self::Car,
        Self::Bicycle,
        Self::Motorcycle,
        Self::Dog,
        Self::Cat,
        Self::Truck,
        Self::Bus,
        Self::Bird,
        Self::Horse,
        Self::Cow,
        Self::Sheep,
        Self::Bear,
    ];
    /// What is looked for unless the owner says otherwise. The rest is for few
    /// places, and would only be noise in most.
    pub const USUAL: [Self; 8] = [
        Self::Person,
        Self::Car,
        Self::Truck,
        Self::Bus,
        Self::Bicycle,
        Self::Motorcycle,
        Self::Dog,
        Self::Cat,
    ];

    /// Those that people live with and give a name.
    pub const PETS: [Self; 2] = [Self::Cat, Self::Dog];

    pub fn name(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Car => "car",
            Self::Bicycle => "bicycle",
            Self::Motorcycle => "motorcycle",
            Self::Dog => "dog",
            Self::Cat => "cat",
            Self::Truck => "truck",
            Self::Bus => "bus",
            Self::Bird => "bird",
            Self::Horse => "horse",
            Self::Cow => "cow",
            Self::Sheep => "sheep",
            Self::Bear => "bear",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.name() == name)
    }
}

impl fmt::Display for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Settings of `nvr analyze` and defaults for all cameras.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Detect {
    pub enabled: bool,
    pub model: PathBuf,
    /// Library of ONNX Runtime.
    pub runtime: PathBuf,
    pub fps: f32,
    pub objects: Vec<Object>,
    /// From 0 to 1. An event needs at least one detection this certain. Usually
    /// the model knows best, as each gives other scores.
    pub min_score: Option<f32>,
    pub min_scores: BTreeMap<Object, f32>,
    /// Smallest change of brightness, from 0 to 255, that counts as motion.
    pub motion_threshold: f32,
    /// Smaller objects make no events. The longer side, as a part of the picture.
    pub min_size: f32,
    /// How long events are kept.
    pub keep_days: f64,
}

impl Default for Detect {
    fn default() -> Self {
        Self {
            enabled: true,
            model: "/usr/share/nvr/models/detector.onnx".into(),
            runtime: "/usr/lib/onnxruntime/libonnxruntime.so".into(),
            fps: 5.0,
            objects: Object::USUAL.to_vec(),
            min_score: None,
            min_scores: BTreeMap::new(),
            motion_threshold: 20.0,
            min_size: 0.0,
            keep_days: 60.0,
        }
    }
}

/// Points relative to the picture, from 0 to 1, starting at the top left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Polygon(pub Vec<[f32; 2]>);

impl Zone {
    /// The rectangle on the ground whose sides are known.
    pub fn measured(&self) -> Option<(&Polygon, [f32; 2])> {
        Some((self.scale.as_ref().unwrap_or(&self.area), self.size_m?))
    }
}

impl Polygon {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let mut inside = false;
        let mut previous = self.0.last().copied().unwrap_or_default();
        for &[x1, y1] in &self.0 {
            let [x0, y0] = previous;
            if (y0 > y) != (y1 > y) && x < (x1 - x0) * (y - y0) / (y1 - y0) + x0 {
                inside = !inside;
            }
            previous = [x1, y1];
        }
        inside
    }

    /// Whether it has four corners and none of them goes inwards, as a rectangle on the
    /// ground looks from everywhere.
    pub fn is_road(&self) -> bool {
        let Ok(p): Result<[[f32; 2]; 4], _> = self.0.as_slice().try_into() else {
            return false;
        };
        let turn = |i: usize| {
            let ([ax, ay], [bx, by], [cx, cy]) = (p[i], p[(i + 1) % 4], p[(i + 2) % 4]);
            (bx - ax) * (cy - by) - (by - ay) * (cx - bx)
        };
        let turns = [0, 1, 2, 3].map(turn);
        turns.iter().all(|t| *t > 1e-5) || turns.iter().all(|t| *t < -1e-5)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub name: String,
    pub area: Polygon,
    /// Who only passes through does not count. In seconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stay_s: f32,
    /// How far it is on the ground from the first corner to the second, and from there to the
    /// third, in metres. Then the four corners are a rectangle, and speeds are measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_m: Option<[f32; 2]>,
    /// Another rectangle on the same ground that `size_m` is about, so that the zone can have
    /// any shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Polygon>,
}

/// Where something is taken for these objects by mistake. Everything else is still
/// looked for there, and so is motion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ignored {
    pub objects: Vec<Object>,
    pub area: Polygon,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(n: &f32) -> bool {
    *n == 0.0
}

/// `[camera.detect]`: everything missing is taken from `[detect]`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct RawCameraDetect {
    enabled: Option<bool>,
    fps: Option<f32>,
    objects: Option<Vec<Object>>,
    min_score: Option<f32>,
    min_scores: BTreeMap<Object, f32>,
    motion_threshold: Option<f32>,
    min_size: Option<f32>,
    masks: Vec<Polygon>,
    ignore: Vec<Ignored>,
    zones: Vec<Zone>,
    only_zones: bool,
    recognise: Option<bool>,
    watch_view: Option<bool>,
}

/// Complete settings of one camera.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraDetect {
    pub fps: f32,
    /// What to look for, with the lowest accepted score, or none to leave it to
    /// the model.
    pub objects: BTreeMap<Object, Option<f32>>,
    pub motion_threshold: f32,
    pub min_size: f32,
    /// Motion and objects standing here are ignored.
    pub masks: Vec<Polygon>,
    pub ignore: Vec<Ignored>,
    pub zones: Vec<Zone>,
    /// Events are made only by objects that were in one of the zones.
    pub only_zones: bool,
    /// Number plates, faces, cats and dogs, if they are looked for at all.
    pub recognise: bool,
    /// Whether somebody wants to know when the camera is covered or turned.
    pub watch_view: bool,
}

impl CameraDetect {
    /// Whether an object that stands here does not count.
    pub fn ignores(&self, object: Object, x: f32, y: f32) -> bool {
        self.masks.iter().any(|m| m.contains(x, y))
            || (self.ignore.iter()).any(|i| i.objects.contains(&object) && i.area.contains(x, y))
    }
}

fn check_numbers(
    who: &str,
    fps: f32,
    scores: impl IntoIterator<Item = f32>,
    motion: f32,
    size: f32,
    problems: &mut Vec<String>,
) {
    if !(0.5..=30.0).contains(&fps) {
        problems.push(format!("{who}: fps must be between 0.5 and 30"));
    }
    if scores.into_iter().any(|s| !(0.1..=1.0).contains(&s)) {
        problems.push(format!("{who}: scores must be between 0.1 and 1"));
    }
    if !(2.0..=200.0).contains(&motion) {
        problems.push(format!("{who}: motion_threshold must be between 2 and 200"));
    }
    if !(0.0..=0.9).contains(&size) {
        problems.push(format!("{who}: min_size must be between 0 and 0.9"));
    }
}

impl Detect {
    pub(crate) fn check(&self, problems: &mut Vec<String>) {
        let scores = self.min_scores.values().copied().chain(self.min_score);
        check_numbers(
            "detect",
            self.fps,
            scores,
            self.motion_threshold,
            self.min_size,
            problems,
        );
        if !self.keep_days.is_finite() || self.keep_days <= 0.0 {
            problems.push("detect: keep_days must be greater than zero".into());
        }
    }

    /// `None` if nothing should be detected on this camera.
    pub(crate) fn camera(
        &self,
        raw: RawCameraDetect,
        who: &str,
        problems: &mut Vec<String>,
    ) -> Option<CameraDetect> {
        let who = format!("{who}: detect");
        let score = |o: Object| {
            let of = |scores: &BTreeMap<Object, f32>| scores.get(&o).copied();
            of(&raw.min_scores)
                .or(raw.min_score)
                .or_else(|| of(&self.min_scores))
                .or(self.min_score)
        };
        let wanted = raw.objects.as_ref().unwrap_or(&self.objects);
        let settings = CameraDetect {
            fps: raw.fps.unwrap_or(self.fps),
            objects: wanted.iter().map(|o| (*o, score(*o))).collect(),
            motion_threshold: raw.motion_threshold.unwrap_or(self.motion_threshold),
            min_size: raw.min_size.unwrap_or(self.min_size),
            masks: raw.masks,
            ignore: raw.ignore,
            zones: raw.zones,
            only_zones: raw.only_zones,
            recognise: raw.recognise.unwrap_or(true),
            watch_view: raw.watch_view.unwrap_or(true),
        };
        let scores = settings.objects.values().copied().flatten();
        check_numbers(
            &who,
            settings.fps,
            scores,
            settings.motion_threshold,
            settings.min_size,
            problems,
        );
        let mut names = BTreeSet::new();
        for zone in &settings.zones {
            if zone.name.trim().is_empty() || !names.insert(&zone.name) {
                problems.push(format!(
                    "{who}: zone name {:?} is empty or used twice",
                    zone.name
                ));
            }
        }
        if !settings
            .zones
            .iter()
            .all(|z| (0.0..=3600.0).contains(&z.stay_s))
        {
            problems.push(format!("{who}: stay_s must be between 0 and 3600"));
        }
        for zone in &settings.zones {
            let Some((corners, size)) = zone.measured() else {
                if zone.scale.is_some() {
                    problems.push(format!(
                        "{who}: the scale of zone {:?} needs size_m, how long its sides are",
                        zone.name
                    ));
                }
                continue;
            };
            if !corners.is_road() || !size.iter().all(|m| (1.0..=1000.0).contains(m)) {
                problems.push(format!(
                    "{who}: to measure speed, zone {:?} or its scale needs four corners that are a \
                     rectangle on the ground, and size_m = [a, b] from 1 to 1000 metres",
                    zone.name
                ));
            }
        }
        let areas = settings.zones.iter().map(|z| &z.area);
        let ignored = settings.ignore.iter().map(|i| &i.area);
        let scales = settings.zones.iter().filter_map(|z| z.scale.as_ref());
        for Polygon(points) in areas.chain(scales).chain(&settings.masks).chain(ignored) {
            let inside = |p: &[f32; 2]| p.iter().all(|v| (0.0..=1.0).contains(v));
            if points.len() < 3 || !points.iter().all(inside) {
                problems.push(format!(
                    "{who}: an area needs at least 3 points [x, y] with values from 0 to 1"
                ));
            }
        }
        if settings.ignore.iter().any(|i| i.objects.is_empty()) {
            problems.push(format!("{who}: ignore needs objects; use masks for all"));
        }
        if settings.only_zones && settings.zones.is_empty() {
            problems.push(format!("{who}: only_zones needs at least one zone"));
        }
        let enabled = self.enabled && raw.enabled.unwrap_or(true);
        (enabled && !settings.objects.is_empty()).then_some(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygons_know_their_inside() {
        // An L: the top right quarter is missing.
        let l = Polygon(vec![
            [0.0, 0.0],
            [0.5, 0.0],
            [0.5, 0.5],
            [1.0, 0.5],
            [1.0, 1.0],
            [0.0, 1.0],
        ]);
        assert!(l.contains(0.25, 0.25) && l.contains(0.75, 0.75));
        assert!(!l.contains(0.75, 0.25) && !l.contains(1.2, 0.7));
        assert!(!Polygon(vec![]).contains(0.5, 0.5));
    }

    #[test]
    fn only_what_can_be_a_rectangle_is_a_road() {
        let road = |points: &[[f32; 2]]| Polygon(points.to_vec()).is_road();
        let [a, b, c, d] = [[0.4, 0.3], [0.6, 0.3], [0.9, 0.9], [0.1, 0.9]];
        assert!(road(&[a, b, c, d]) && road(&[d, c, b, a]));
        // Crossed, bent inwards, in one line, and with too many corners.
        assert!(!road(&[a, c, b, d]) && !road(&[a, b, [0.5, 0.4], d]));
        assert!(!road(&[a, b, [0.8, 0.3], d]) && !road(&[a, b, c, [0.5, 0.95], d]));
        assert!(!road(&[a, b, c]));
    }

    #[test]
    fn names_are_the_same_everywhere() {
        for object in Object::ALL {
            assert_eq!(Object::from_name(object.name()), Some(object));
            let json = serde_json::to_string(&object).unwrap();
            assert_eq!(json, format!("{:?}", object.name()));
        }
    }
}
