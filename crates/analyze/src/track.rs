//! Follows objects from picture to picture and turns them into events.
//!
//! Association works like ByteTrack: certain detections are paired first, then
//! uncertain ones may continue an object that is already known, but never start
//! a new one. Because pictures are only a few per second, boxes are enlarged
//! before they are compared, so that a fast object still overlaps itself.

use std::collections::{BTreeMap, VecDeque};

use config::{CameraDetect, Object};
use events::{Area, Change, Event, Point, Speed};

use crate::assign::assign;
use crate::detect::{Detection, LOWEST_SCORE, USUAL_SCORE, overlap};
use crate::pace::{Pace, faster};

/// Detections above this can start following an object.
const CERTAIN: f32 = 0.5;
/// Enlargement of boxes on each side, relative to their size.
const REACH: f32 = 0.5;
/// Smallest overlap of enlarged boxes that still means the same object.
const SAME: f32 = 0.15;
/// Uncertain detections have to fit better.
const SAME_UNCERTAIN: f32 = 0.5;
/// The model may take a person for a dog for a moment. To continue an object as
/// something of another kind, the boxes themselves have to agree this much.
const SAME_OTHER_KIND: f32 = 0.5;
/// Share of the votes one class needs before an event may begin.
const AGREED: f32 = 0.6;
/// The model sometimes sees a person and a part of the same person. The smaller
/// one lies this much inside the larger one ...
const INSIDE: f32 = 0.85;
/// ... and is not much smaller. Somebody in front of somebody else usually is.
const PART: f32 = 0.4;
/// Pictures with the object before an event may begin.
const CONFIRMED: u32 = 3;
/// A moving object that is not seen for this long is gone.
const GONE_MS: i64 = 3_000;
/// One that stands still may be hidden or missed by the model for longer.
const GONE_STILL_MS: i64 = 60_000;
/// Without a noticeable move for this long an object stands still.
const STILL_MS: i64 = 10_000;
/// An event ends when its object stands still for this long.
const END_STILL_MS: i64 = 60_000;
/// People and animals that move again this soon continue their event. A vehicle
/// that leaves is a new one.
const RESTED_MS: i64 = 600_000;
/// An event this long is not continued. Otherwise an evening at a table would be
/// one event that began hours ago.
const LONGEST_MS: i64 = 1_800_000;
/// Who was never seen moving has to be this much more certain than the settings
/// say, because most of what the model finds then are things.
const SURER: f32 = 0.15;
/// ... but not more than this, which the model reaches for somebody well visible.
const SUREST: f32 = 0.9;
/// Who comes back to the same place this soon continues the event. In a door or
/// behind a table people disappear again and again.
const AGAIN_MS: i64 = 30_000;
/// Smallest overlap of the last place and the new one for that.
const SAME_AGAIN: f32 = 0.3;
/// Something that only stands where an event ended makes no other one for this
/// long since it was last seen there: a coat that looks like a person, or a
/// person at a desk.
const KNOWN_MS: i64 = 3_600_000;
/// Smallest overlap with such a place.
const SAME_PLACE: f32 = 0.5;
/// Remembered places of one camera.
const PLACES: usize = 32;
/// People and animals make an event even without moving if they stay this long.
const NOTICED_MS: i64 = 3_000;
/// Points of the way are at most this far apart in time, unless nothing is seen.
const POINT_MS: i64 = 1_000;
/// ... or in space, relative to the picture.
const POINT_MOVE: f32 = 0.02;
/// Places remembered from before the event begins.
const HISTORY: usize = 64;
/// ... and none older than this, because a parked car is looked at only now and then.
const HISTORY_MS: i64 = 15_000;
/// A new thumbnail has to be this much better than the last one.
const BETTER: f32 = 1.15;
/// Pictures of one event for searching: at its beginning and then after 2, 4, 8
/// and 16 s, because most happens at the beginning.
const SIGHTS: u32 = 5;
const SIGHT_MS: i64 = 2_000;
/// How often a running event is saved without another reason.
const SAVE_MS: i64 = 5_000;
/// Out of a zone and in again counts once it was so long on either side. At the edge
/// the feet go to and fro with every picture.
const TURNED_MS: i64 = 1_000;
/// Longer ways are cut off.
const WAY: usize = 32;

/// When a picture was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    pub wall_ms: i64,
    /// By a clock that nobody sets.
    pub mono_ms: i64,
}

/// What has to be stored after one picture.
#[derive(Debug, Default)]
pub struct Update {
    pub changes: Vec<Change>,
    /// Events for which this picture is the best so far, with the place to show.
    pub thumbnails: Vec<(i64, Area)>,
    /// Places to remember for searching, or the whole scene.
    pub sights: Vec<(i64, Option<Area>)>,
    pub started: u32,
}

const VEHICLE: u8 = 1;

/// Classes that are often confused for more than a moment.
pub fn kind(object: Object) -> u8 {
    match object {
        Object::Person => 0,
        Object::Car | Object::Truck | Object::Bus | Object::Bicycle | Object::Motorcycle => VEHICLE,
        Object::Dog
        | Object::Cat
        | Object::Bird
        | Object::Horse
        | Object::Cow
        | Object::Sheep
        | Object::Bear => 2,
    }
}

/// A pickup is a car in one picture and a truck in the next one. Neither is doubt
/// that something is there.
fn alike(a: Object, b: Object) -> bool {
    let large = |o| matches!(o, Object::Car | Object::Truck | Object::Bus);
    a == b || large(a) && large(b)
}

/// What a detection means for a camera, or `None` for nothing. Where trucks are not
/// looked for but cars are, only as much as it looks like a car counts.
fn meant(d: &Detection, wanted: &BTreeMap<Object, Option<f32>>) -> Option<Detection> {
    let large = matches!(d.object, Object::Truck | Object::Bus);
    if !large || wanted.contains_key(&d.object) || !wanted.contains_key(&Object::Car) {
        return Some(*d);
    }
    (d.as_car >= LOWEST_SCORE).then_some(Detection {
        object: Object::Car,
        score: d.as_car,
        ..*d
    })
}

fn centre(a: &Area) -> (f32, f32) {
    (a.x + a.w / 2.0, a.y + a.h / 2.0)
}

fn enlarged(a: &Area) -> Area {
    Area {
        x: a.x - a.w * REACH,
        y: a.y - a.h * REACH,
        w: a.w * (1.0 + 2.0 * REACH),
        h: a.h * (1.0 + 2.0 * REACH),
    }
}

/// Whether something at `a` moved to `b`, more than boxes tremble.
fn moved(a: &Area, b: &Area) -> bool {
    let ((x0, y0), (x1, y1)) = (centre(a), centre(b));
    let far = |d: f32, size: f32| d.abs() > 0.35 * size;
    far(x1 - x0, a.w.min(b.w)) || far(y1 - y0, a.h.min(b.h)) || overlap(a, b) < 0.4
}

/// Whether one of the boxes is probably a part of the same object as the other.
fn same_object(a: &Area, b: &Area) -> bool {
    let width = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let height = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    let common = width.max(0.0) * height.max(0.0);
    common >= INSIDE * (a.w * a.h).min(b.w * b.h) && overlap(a, b) >= PART
}

/// Position and speed, smoothed with constant weights (an alpha-beta filter,
/// which is what a Kalman filter settles to at a steady rate).
#[derive(Debug, Clone)]
struct Motion {
    /// Centre x and y, width, height.
    state: [f32; 4],
    per_s: [f32; 4],
    at_ms: i64,
}

impl Motion {
    const POSITION: f32 = 0.7;
    const SPEED: f32 = 0.35;
    /// Beyond this a prediction is only a guess.
    const FURTHEST_S: f32 = 1.0;

    fn new(area: &Area, at_ms: i64) -> Self {
        let (x, y) = centre(area);
        Self {
            state: [x, y, area.w, area.h],
            per_s: [0.0; 4],
            at_ms,
        }
    }
    fn at(&self, at_ms: i64) -> Area {
        let s = ((at_ms - self.at_ms) as f32 / 1000.0).clamp(0.0, Self::FURTHEST_S);
        let [x, y, _, _]: [f32; 4] = std::array::from_fn(|i| self.state[i] + self.per_s[i] * s);
        // Sizes change slowly and must stay positive, so they are not predicted.
        let [_, _, w, h] = self.state;
        Area {
            x: x - w / 2.0,
            y: y - h / 2.0,
            w,
            h,
        }
    }
    fn add(&mut self, area: &Area, at_ms: i64) {
        let seconds = (at_ms - self.at_ms) as f32 / 1000.0;
        let expected = self.at(at_ms);
        let (ex, ey) = centre(&expected);
        let (x, y) = centre(area);
        let measured = [x, y, area.w, area.h];
        let expected = [ex, ey, expected.w, expected.h];
        for i in 0..4 {
            let error = measured[i] - expected[i];
            self.state[i] = expected[i] + Self::POSITION * error;
            if i < 2 && seconds > 0.02 {
                self.per_s[i] += Self::SPEED * error / seconds;
            }
        }
        self.at_ms = at_ms;
    }
}

struct Open {
    event: Event,
    last_point: Point,
    saved_ms: i64,
    began_ms: i64,
    sights: u32,
    /// The zones in which it is, as they were told last.
    inside: Vec<String>,
}

/// An event that has just ended and may go on.
struct Left {
    open: Open,
    votes: [f32; Object::ALL.len()],
    best: Point,
    thumbnail_quality: f32,
    zones: Vec<String>,
    /// Those of them in which it was at the end.
    inside: Vec<String>,
    kind: u8,
    area: Area,
    last_ms: i64,
}

impl Left {
    fn new(track: &mut Track, open: Open, settings: &CameraDetect) -> Self {
        let all = settings.zones.iter().zip(&track.presence);
        let inside = all.filter(|(_, p)| p.inside && p.counted);
        Self {
            open,
            votes: track.votes,
            best: track.best,
            thumbnail_quality: track.thumbnail_quality,
            inside: inside.map(|(zone, _)| zone.name.clone()).collect(),
            zones: std::mem::take(&mut track.zones),
            kind: kind(track.object()),
            area: track.area,
            last_ms: track.last.mono_ms,
        }
    }
    fn short(&self) -> bool {
        self.open.event.last_ms - self.open.event.start_ms < LONGEST_MS
    }
}

/// Where an event ended.
struct Place {
    kind: u8,
    area: Area,
    seen_ms: i64,
}

#[derive(Clone, Copy, Default)]
struct Presence {
    inside: bool,
    since_ms: i64,
    /// This stay is in the list of zones already.
    counted: bool,
}

struct Track {
    motion: Motion,
    /// Sum of scores for each class.
    votes: [f32; Object::ALL.len()],
    seen: u32,
    first: Taken,
    last: Taken,
    /// Where it was seen last.
    area: Area,
    /// Where the object was when it last moved noticeably, and when that was.
    anchor: Area,
    moved_ms: i64,
    /// Moved since it was first seen or since its last event ended.
    has_moved: bool,
    /// An event was made for it before.
    had_event: bool,
    best: Point,
    thumbnail_quality: f32,
    /// One that it has left and entered again is in here again.
    zones: Vec<String>,
    /// For each zone of the settings.
    presence: Vec<Presence>,
    /// The names of those in which it is now.
    inside: Vec<String>,
    /// For each zone that measures speed.
    paces: Vec<Pace>,
    /// The highest so far.
    speed: Option<Speed>,
    history: VecDeque<Point>,
    open: Option<Open>,
    /// Its event that ended because it stood still.
    rested: Option<Left>,
}

impl Track {
    fn new(d: &Detection, at: Taken, settings: &CameraDetect) -> Self {
        let point = Point {
            time_ms: at.wall_ms,
            area: d.area,
            score: d.score,
        };
        Self {
            motion: Motion::new(&d.area, at.mono_ms),
            votes: [0.0; Object::ALL.len()],
            seen: 0,
            first: at,
            last: at,
            area: d.area,
            anchor: d.area,
            moved_ms: at.mono_ms,
            has_moved: false,
            had_event: false,
            best: point,
            thumbnail_quality: 0.0,
            zones: Vec::new(),
            presence: Vec::new(),
            inside: Vec::new(),
            paces: Pace::all(&settings.zones),
            speed: None,
            history: VecDeque::new(),
            open: None,
            rested: None,
        }
    }

    fn object(&self) -> Object {
        let best = Object::ALL
            .into_iter()
            .zip(self.votes)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        best.map_or(Object::Person, |(o, _)| o)
    }

    /// Whether this is what was seen in the other event a moment ago.
    fn continues(&self, left: &Left) -> bool {
        let first = self.history.front().map_or(self.area, |p| p.area);
        kind(self.object()) == left.kind
            && left.short()
            && (1..=AGAIN_MS).contains(&(self.first.mono_ms - left.last_ms))
            && overlap(&first, &left.area) >= SAME_AGAIN
    }

    fn still(&self, now_ms: i64) -> bool {
        now_ms - self.moved_ms > STILL_MS
    }

    fn see(&mut self, d: &Detection, at: Taken, settings: &CameraDetect) {
        self.motion.add(&d.area, at.mono_ms);
        for (object, votes) in Object::ALL.into_iter().zip(&mut self.votes) {
            if object == d.object {
                *votes += d.score;
            }
        }
        self.seen += 1;
        self.last = at;
        self.area = d.area;
        if moved(&self.anchor, &d.area) {
            self.anchor = d.area;
            self.moved_ms = at.mono_ms;
            self.has_moved = true;
        }
        let point = Point {
            time_ms: at.wall_ms,
            area: d.area,
            score: d.score,
        };
        if d.score > self.best.score {
            self.best = point;
        }
        let (x, y) = foot(&d.area);
        self.presence
            .resize(settings.zones.len(), Presence::default());
        for (zone, p) in settings.zones.iter().zip(&mut self.presence) {
            let inside = zone.area.contains(x, y);
            if inside != p.inside {
                (p.inside, p.since_ms) = (inside, at.mono_ms);
            }
            if let Some(pace) = self.paces.iter_mut().find(|p| p.is_of(zone)) {
                let speed = pace.see(&d.area, inside, at.mono_ms);
                self.speed = faster(self.speed.take(), speed);
            }
            let long = at.mono_ms - p.since_ms;
            if !inside {
                p.counted &= long < TURNED_MS;
                continue;
            }
            let again = self.zones.contains(&zone.name);
            let enough = long as f32 >= zone.stay_s * 1000.0 && (!again || long >= TURNED_MS);
            if p.counted || !enough {
                continue;
            }
            p.counted = true;
            // Where it has never been is told in any case.
            if self.zones.last() != Some(&zone.name) && (!again || self.zones.len() < WAY) {
                self.zones.push(zone.name.clone());
            }
        }
        self.note_inside(settings);
        if self.open.is_none() {
            let old = |p: &Point| (point.time_ms - p.time_ms).abs() > HISTORY_MS;
            while self.history.len() >= HISTORY || self.history.front().is_some_and(old) {
                self.history.pop_front();
            }
            self.history.push_back(point);
        }
    }

    /// Only vehicles. The boxes of people change with every step.
    fn speed(&self) -> Option<Speed> {
        (self.speed.clone()).filter(|_| kind(self.object()) == VEHICLE)
    }

    fn note_inside(&mut self, settings: &CameraDetect) {
        let zones = settings.zones.iter().zip(&self.presence);
        let now = zones.filter(|(_, p)| p.counted).map(|(zone, _)| &zone.name);
        if !now.clone().eq(&self.inside) {
            self.inside = now.cloned().collect();
        }
    }

    /// After an event only something new makes another one.
    fn rest(&mut self) {
        self.has_moved = false;
        self.thumbnail_quality = 0.0;
        self.best.score = 0.0;
        self.zones.clear();
        self.inside.clear();
        self.speed = None;
        for p in &mut self.presence {
            p.counted = false;
        }
    }

    /// Whether an event should begin now.
    fn notable(&self, settings: &CameraDetect) -> bool {
        let object = self.object();
        let certain = settings.objects.get(&object).is_some_and(|score| {
            let score = score.unwrap_or(USUAL_SCORE);
            let still = (score + SURER).min(SUREST).max(score);
            self.best.score >= if self.has_moved { score } else { still }
        });
        let all: f32 = self.votes.iter().sum();
        let votes = Object::ALL.into_iter().zip(self.votes);
        let agreed = votes
            .filter(|(o, _)| alike(*o, object))
            .map(|(_, v)| v)
            .sum::<f32>()
            >= AGREED * all;
        let stayed = kind(object) != VEHICLE
            && !self.had_event
            && self.last.mono_ms - self.first.mono_ms >= NOTICED_MS;
        certain
            && agreed
            && self.seen >= CONFIRMED
            && (self.has_moved || stayed)
            && self.area.w.max(self.area.h) >= settings.min_size
            && !(settings.only_zones && self.zones.is_empty())
    }
}

/// Where an object stands, which decides about zones and masks.
///
/// Who is so close that the feet are cut off stands on the lower edge, which
/// belongs to no area, and has to count as inside.
fn foot(a: &Area) -> (f32, f32) {
    (a.x + a.w / 2.0, (a.y + a.h).min(0.999))
}

/// How well a thumbnail would show the object.
fn quality(d: &Detection) -> f32 {
    let a = &d.area;
    let cut = a.x < 0.005 || a.y < 0.005 || a.x + a.w > 0.995 || a.y + a.h > 0.995;
    d.score * (a.w * a.h).sqrt() * if cut { 0.6 } else { 1.0 }
}

/// All objects of one camera.
pub struct Tracker {
    camera: String,
    settings: CameraDetect,
    tracks: Vec<Track>,
    left: Vec<Left>,
    places: VecDeque<Place>,
}

impl Tracker {
    pub fn new(camera: &str, settings: CameraDetect) -> Self {
        Self {
            camera: camera.into(),
            settings,
            tracks: Vec::new(),
            left: Vec::new(),
            places: VecDeque::new(),
        }
    }

    /// Whether the next picture has to be looked at even without motion.
    pub fn wants_look(&self, mono_ms: i64) -> bool {
        self.tracks.iter().any(|t| !t.still(mono_ms))
    }

    /// `new_id` gives numbers to events.
    pub fn update(
        &mut self,
        at: Taken,
        detections: &[Detection],
        new_id: &mut impl FnMut() -> i64,
    ) -> Update {
        let mut result = Update::default();
        self.expire(at, &mut result);

        // Also what nobody asked for: a cat that the model takes for a person now
        // and then would otherwise be left with the votes for a person only.
        let usable: Vec<Detection> = detections
            .iter()
            .filter_map(|d| meant(d, &self.settings.objects))
            .filter(|d| {
                let (x, y) = foot(&d.area);
                !self.settings.ignores(d.object, x, y)
            })
            .collect();
        let (certain, uncertain): (Vec<_>, Vec<_>) =
            usable.iter().partition(|d| d.score >= CERTAIN);

        let all: Vec<usize> = (0..self.tracks.len()).collect();
        let (left_tracks, new) = self.pair(at, &all, &certain, SAME, &mut result);
        // Something not seen for a while should not continue by an uncertain guess.
        let recent: Vec<usize> = left_tracks
            .into_iter()
            .filter(|t| at.mono_ms - self.tracks[*t].last.mono_ms < 1_000)
            .collect();
        self.pair(at, &recent, &uncertain, SAME_UNCERTAIN, &mut result);

        for d in new {
            let mut track = Track::new(d, at, &self.settings);
            track.see(d, at, &self.settings);
            self.tracks.push(track);
        }
        self.begin(at, new_id, &mut result);
        result
    }

    /// Continues tracks with the detections that fit. Returns what is left.
    fn pair<'d>(
        &mut self,
        at: Taken,
        tracks: &[usize],
        detections: &[&'d Detection],
        lowest: f32,
        result: &mut Update,
    ) -> (Vec<usize>, Vec<&'d Detection>) {
        let similarity: Vec<Vec<f32>> = tracks
            .iter()
            .map(|t| {
                let track = &self.tracks[*t];
                let expected = track.motion.at(at.mono_ms);
                let reach = enlarged(&expected);
                let kind_of_track = kind(track.object());
                detections
                    .iter()
                    .map(|d| {
                        if kind(d.object) == kind_of_track {
                            overlap(&reach, &enlarged(&d.area))
                        } else {
                            // Always worse than a similar one of the same kind.
                            let same = overlap(&expected, &d.area);
                            if same > SAME_OTHER_KIND {
                                same / 2.0
                            } else {
                                0.0
                            }
                        }
                    })
                    .collect()
            })
            .collect();
        let pairs = assign(&similarity, lowest);
        for (t, d) in &pairs {
            let track = &mut self.tracks[tracks[*t]];
            track.see(detections[*d], at, &self.settings);
            continue_event(track, detections[*d], at, result);
        }
        let tracks = tracks
            .iter()
            .enumerate()
            .filter(|(i, _)| !pairs.iter().any(|(t, _)| t == i))
            .map(|(_, t)| *t)
            .collect();
        let detections = detections
            .iter()
            .enumerate()
            .filter(|(i, _)| !pairs.iter().any(|(_, d)| d == i))
            .map(|(_, d)| *d)
            .collect();
        (tracks, detections)
    }

    fn begin(&mut self, at: Taken, new_id: &mut impl FnMut() -> i64, result: &mut Update) {
        for i in 0..self.tracks.len() {
            let track = &self.tracks[i];
            if track.open.is_some() || track.last != at || !track.notable(&self.settings) {
                continue;
            }
            // It waits. If it turns out to be somebody else, the event begins
            // once they part, with the whole way that is remembered.
            let doubled = self.tracks.iter().any(|t| {
                t.open.is_some()
                    && t.last == at
                    && kind(t.object()) == kind(track.object())
                    && same_object(&t.area, &track.area)
            });
            if doubled {
                continue;
            }
            let rested = self.tracks[i]
                .rested
                .take()
                .filter(|r| r.kind != VEHICLE && r.short() && at.mono_ms - r.last_ms <= RESTED_MS);
            if let Some(rested) = rested {
                resume(&mut self.tracks[i], rested, at, &self.settings, result);
                continue;
            }
            let track = &self.tracks[i];
            if let Some(l) = self.left.iter().position(|l| track.continues(l)) {
                let left = self.left.swap_remove(l);
                resume(&mut self.tracks[i], left, at, &self.settings, result);
                continue;
            }
            if !track.has_moved {
                let kind = kind(track.object());
                let known = self
                    .places
                    .iter_mut()
                    .find(|p| p.kind == kind && overlap(&p.area, &track.area) >= SAME_PLACE);
                if let Some(place) = known {
                    place.seen_ms = at.mono_ms;
                    continue;
                }
            }
            let track = &mut self.tracks[i];
            let id = new_id();
            let history = std::mem::take(&mut track.history);
            let start_ms = history.front().map_or(at.wall_ms, |p| p.time_ms);
            let event = Event {
                id,
                camera: self.camera.clone(),
                object: track.object(),
                start_ms: start_ms.min(at.wall_ms),
                last_ms: at.wall_ms,
                end_ms: None,
                score: track.best.score,
                best_ms: track.best.time_ms,
                area: track.best.area,
                zones: track.zones.clone(),
                speed: track.speed(),
                description: None,
                recognised: events::Recognised::default(),
            };
            result.started += 1;
            result.changes.push(Change::Event(event.clone()));
            let last_point = history.back().copied().unwrap_or(track.best);
            let points = history.into_iter().map(|p| Change::Point(id, p));
            result.changes.extend(points);
            result.thumbnails.push((id, last_point.area));
            result.sights.push((id, Some(last_point.area)));
            result.sights.push((id, None));
            track.thumbnail_quality = quality(&Detection {
                object: event.object,
                score: last_point.score,
                as_car: 0.0,
                area: last_point.area,
            });
            track.had_event = true;
            track.open = Some(Open {
                event,
                last_point,
                saved_ms: at.mono_ms,
                began_ms: at.mono_ms,
                sights: 1,
                inside: Vec::new(),
            });
            tell_inside(track, result);
        }
    }

    /// Ends events and forgets objects that are gone.
    fn expire(&mut self, at: Taken, result: &mut Update) {
        self.left
            .retain(|l| at.mono_ms - l.last_ms <= AGAIN_MS + NOTICED_MS + GONE_MS);
        self.places.retain(|p| at.mono_ms - p.seen_ms <= KNOWN_MS);
        let (left, places, settings) = (&mut self.left, &mut self.places, &self.settings);
        self.tracks.retain_mut(|track| {
            let unseen = at.mono_ms - track.last.mono_ms;
            let limit = if track.still(track.last.mono_ms) {
                GONE_STILL_MS
            } else {
                GONE_MS
            };
            let gone = unseen > limit;
            if gone || at.mono_ms - track.moved_ms > END_STILL_MS {
                if let Some(open) = end(track, result) {
                    remember(places, track, at);
                    let mut ended = Left::new(track, open, settings);
                    if gone {
                        left.push(ended);
                    } else {
                        // The track itself goes on and keeps its votes.
                        ended.votes = Default::default();
                        track.rested = Some(ended);
                    }
                }
                track.rest();
            }
            !gone
        });
    }

    /// The camera cannot be seen for a while. Everything ends as if it had just gone
    /// out of sight, so it goes on if it is still there soon after.
    pub fn lost(&mut self) -> Update {
        let mut result = Update::default();
        for mut track in std::mem::take(&mut self.tracks) {
            if let Some(open) = end(&mut track, &mut result) {
                remember(&mut self.places, &track, track.last);
                self.left.push(Left::new(&mut track, open, &self.settings));
            }
        }
        result
    }

    /// Ends everything, for example when the program stops.
    pub fn finish(&mut self) -> Update {
        let mut result = Update::default();
        for track in &mut self.tracks {
            end(track, &mut result);
        }
        self.tracks.clear();
        self.left.clear();
        result
    }
}

fn continue_event(track: &mut Track, d: &Detection, at: Taken, result: &mut Update) {
    let (object, speed) = (track.object(), track.speed());
    let Some(open) = &mut track.open else { return };
    let event = &mut open.event;
    let changed = event.object != object
        || event.score < track.best.score
        || event.zones.len() != track.zones.len()
        || event.speed != speed;
    event.object = object;
    event.last_ms = at.wall_ms.max(event.start_ms);
    event.score = track.best.score;
    event.best_ms = track.best.time_ms;
    event.area = track.best.area;
    event.zones.clone_from(&track.zones);
    event.speed = speed;
    if changed || at.mono_ms - open.saved_ms >= SAVE_MS {
        open.saved_ms = at.mono_ms;
        result.changes.push(Change::Event(event.clone()));
    }
    let ((x0, y0), (x1, y1)) = (centre(&open.last_point.area), centre(&d.area));
    let far = (x1 - x0).abs().max((y1 - y0).abs()) > POINT_MOVE;
    let passed = at.wall_ms - open.last_point.time_ms;
    if far || !(0..POINT_MS).contains(&passed) {
        open.last_point = Point {
            time_ms: at.wall_ms,
            area: d.area,
            score: d.score,
        };
        result
            .changes
            .push(Change::Point(event.id, open.last_point));
    }
    let quality = quality(d);
    if quality > track.thumbnail_quality * BETTER {
        track.thumbnail_quality = quality;
        result.thumbnails.push((event.id, d.area));
    }
    if open.sights < SIGHTS && at.mono_ms - open.began_ms >= SIGHT_MS << (open.sights - 1) {
        open.sights += 1;
        result.sights.push((event.id, Some(d.area)));
    }
    tell_inside(track, result);
}

/// Where it stands is told as soon as it is somewhere else.
fn tell_inside(track: &mut Track, result: &mut Update) {
    let Some(open) = &mut track.open else { return };
    if open.inside != track.inside {
        open.inside.clone_from(&track.inside);
        let inside = Change::Inside(open.event.id, open.inside.clone());
        result.changes.push(inside);
    }
}

/// Returns what was open, for the case that the object comes back.
fn end(track: &mut Track, result: &mut Update) -> Option<Open> {
    let mut open = track.open.take()?;
    // Out of sight is out of the zone as well.
    for pace in &mut track.paces {
        track.speed = faster(track.speed.take(), pace.leave());
    }
    open.event.speed = track.speed();
    open.event.end_ms = Some(open.event.last_ms);
    // With its end it is nowhere any more.
    open.inside.clear();
    result.changes.push(Change::Event(open.event.clone()));
    Some(open)
}

/// The same object is back, so its event goes on.
fn resume(track: &mut Track, left: Left, at: Taken, settings: &CameraDetect, result: &mut Update) {
    // Whoever had stayed long enough does not have to do it again.
    for (zone, p) in settings.zones.iter().zip(&mut track.presence) {
        p.counted |= p.inside && left.inside.contains(&zone.name);
    }
    track.note_inside(settings);
    let mut open = left.open;
    for (votes, before) in track.votes.iter_mut().zip(left.votes) {
        *votes += before;
    }
    if left.best.score > track.best.score {
        track.best = left.best;
    }
    // In the order in which they were entered, because that tells the direction.
    let since = std::mem::replace(&mut track.zones, left.zones);
    // Whoever is still where he was has not entered it again.
    for zone in since.into_iter().skip_while(|z| left.inside.contains(z)) {
        let again = track.zones.contains(&zone);
        if track.zones.last() != Some(&zone) && (!again || track.zones.len() < WAY) {
            track.zones.push(zone);
        }
    }
    track.thumbnail_quality = left.thumbnail_quality;
    track.had_event = true;
    let event_id = open.event.id;
    let event = &mut open.event;
    event.object = track.object();
    event.end_ms = None;
    event.last_ms = at.wall_ms.max(event.start_ms);
    event.score = track.best.score;
    event.best_ms = track.best.time_ms;
    event.area = track.best.area;
    event.zones.clone_from(&track.zones);
    track.speed = faster(event.speed.take(), track.speed.take());
    event.speed = track.speed();
    result.changes.push(Change::Event(event.clone()));
    for point in std::mem::take(&mut track.history) {
        open.last_point = point;
        result.changes.push(Change::Point(event.id, point));
    }
    // It may be somebody else, so new pictures are kept as if it had just begun.
    result.sights.push((event_id, Some(track.area)));
    result.sights.push((event_id, None));
    open.saved_ms = at.mono_ms;
    open.began_ms = at.mono_ms;
    open.sights = 1;
    track.open = Some(open);
    tell_inside(track, result);
}

fn remember(places: &mut VecDeque<Place>, track: &Track, at: Taken) {
    let (kind, area) = (kind(track.object()), track.area);
    places.retain(|p| p.kind != kind || overlap(&p.area, &area) < SAME_PLACE);
    if places.len() >= PLACES {
        places.pop_front();
    }
    places.push_back(Place {
        kind,
        area,
        seen_ms: at.mono_ms,
    });
}

#[cfg(test)]
mod tests {
    use config::{Polygon, Zone};

    use super::*;

    fn settings() -> CameraDetect {
        CameraDetect {
            fps: 5.0,
            objects: Object::ALL.into_iter().map(|o| (o, Some(0.6))).collect(),
            motion_threshold: 20.0,
            min_size: 0.0,
            masks: vec![],
            ignore: vec![],
            zones: vec![],
            only_zones: false,
            recognise: true,
            watch_view: true,
        }
    }

    fn see(object: Object, score: f32, x: f32, y: f32) -> Detection {
        let area = Area {
            x,
            y,
            w: 0.1,
            h: 0.2,
        };
        Detection {
            object,
            score,
            as_car: 0.0,
            area,
        }
    }

    /// Runs the tracker at 5 pictures per second and keeps the last state of
    /// every event, as the database would.
    struct Bench {
        tracker: Tracker,
        ms: i64,
        next: i64,
        events: BTreeMap<i64, Event>,
        points: Vec<(i64, Point)>,
        thumbnails: Vec<i64>,
        /// When a picture was kept for searching, and whether of the scene.
        sights: Vec<(i64, bool)>,
        /// Where each event is, whenever that was told.
        inside: Vec<(i64, i64, Vec<String>)>,
    }

    impl Bench {
        fn new(settings: CameraDetect) -> Self {
            Self {
                tracker: Tracker::new("gate", settings),
                ms: 0,
                next: 1,
                events: BTreeMap::new(),
                points: vec![],
                thumbnails: vec![],
                sights: vec![],
                inside: vec![],
            }
        }
        fn step(&mut self, detections: &[Detection]) {
            self.ms += 200;
            let at = Taken {
                wall_ms: 1_000_000 + self.ms,
                mono_ms: self.ms,
            };
            let next = &mut self.next;
            let update = self.tracker.update(at, detections, &mut || {
                *next += 1;
                *next - 1
            });
            self.keep(update);
        }
        fn keep(&mut self, update: Update) {
            for change in update.changes {
                match change {
                    Change::Event(e) => drop(self.events.insert(e.id, e)),
                    Change::Point(id, p) => self.points.push((id, p)),
                    Change::Inside(id, zones) => self.inside.push((self.ms, id, zones)),
                    Change::Thumbnail(..)
                    | Change::Picture(..)
                    | Change::Sight(..)
                    | Change::Movement(..)
                    | Change::Span(..) => {}
                }
            }
            self.thumbnails
                .extend(update.thumbnails.iter().map(|t| t.0));
            let ms = self.ms;
            self.sights
                .extend(update.sights.iter().map(|s| (ms, s.1.is_none())));
        }
        fn quiet(&mut self, seconds: i64) {
            for _ in 0..seconds * 5 {
                self.step(&[]);
            }
        }
    }

    #[test]
    fn a_passing_person_is_one_event() {
        let mut b = Bench::new(settings());
        for i in 0..20 {
            // Two pictures without a detection and an uncertain one do no harm.
            let score = if i == 9 { 0.3 } else { 0.5 + i as f32 / 50.0 };
            let person = see(Object::Person, score, 0.1 + i as f32 * 0.03, 0.4);
            b.step(if i == 5 || i == 6 {
                &[]
            } else {
                std::slice::from_ref(&person)
            });
        }
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].end_ms, None);
        b.quiet(4);
        let e = &b.events[&1];
        // The event includes the pictures from before it was certain.
        assert_eq!((e.start_ms, e.end_ms), (1_000_200, Some(1_004_000)));
        assert_eq!((e.object, e.best_ms), (Object::Person, 1_004_000));
        assert!((e.score - 0.88).abs() < 1e-5);
        assert_eq!(b.points[0].1.time_ms, 1_000_200);
        assert_eq!(b.points.len(), 18);
        assert_eq!(b.thumbnails[0], 1);
    }

    #[test]
    fn a_pickup_is_found_though_the_model_cannot_decide() {
        let mut b = Bench::new(settings());
        for i in 0..20 {
            let object = [Object::Truck, Object::Car][i % 2];
            b.step(&[see(object, 0.8, 0.1 + i as f32 * 0.03, 0.4)]);
        }
        assert_eq!(b.events.len(), 1);
    }

    #[test]
    fn where_only_cars_are_wanted_a_truck_counts_as_much_as_it_is_like_one() {
        let found = |wanted: &[Object], as_car| {
            let mut only = settings();
            only.objects.retain(|o, _| wanted.contains(o));
            let mut b = Bench::new(only);
            for i in 0..20 {
                let truck = see(Object::Truck, 0.9, 0.1 + i as f32 * 0.03, 0.4);
                b.step(&[Detection { as_car, ..truck }]);
            }
            b.events.values().map(|e| e.object).collect::<Vec<_>>()
        };
        assert_eq!(found(&[Object::Car], 0.7), [Object::Car]);
        assert_eq!(found(&[Object::Car], 0.3), []);
        assert_eq!(found(&[Object::Car, Object::Truck], 0.7), [Object::Truck]);
        assert_eq!(found(&[Object::Person], 0.7), []);
    }

    #[test]
    fn a_cat_is_not_a_person_where_nobody_asks_for_cats() {
        let mut people = settings();
        people.objects.retain(|o, _| *o == Object::Person);
        let mut b = Bench::new(people);
        for i in 0..40 {
            // Every fourth picture the model is mistaken, and quite sure.
            let (object, score) = match i % 4 {
                1 => (Object::Person, 0.8),
                _ => (Object::Cat, 0.7),
            };
            b.step(&[see(object, score, 0.1 + i as f32 * 0.01, 0.4)]);
        }
        b.quiet(4);
        assert!(b.events.is_empty(), "{:?}", b.events);
        // Somebody who comes after it is still found.
        for i in 0..20 {
            b.step(&[see(Object::Person, 0.8, 0.1 + i as f32 * 0.03, 0.4)]);
        }
        assert_eq!(b.events.len(), 1);
    }

    #[test]
    fn a_few_pictures_are_kept_for_searching() {
        let mut b = Bench::new(settings());
        for i in 0..300 {
            // Back and forth for a minute.
            let x = 0.1 + (i % 40 - 20_i32).abs() as f32 * 0.02;
            b.step(&[see(Object::Person, 0.8, x, 0.4)]);
        }
        assert_eq!(b.events.len(), 1);
        let begin = b.sights[0].0;
        let after = |s: &[(i64, bool)], scene| -> Vec<i64> {
            let wanted = s.iter().filter(|s| s.1 == scene);
            wanted.map(|s| s.0 - begin).collect()
        };
        assert_eq!(after(&b.sights, true), [0]);
        assert_eq!(after(&b.sights, false), [0, 2_000, 4_000, 8_000, 16_000]);
    }

    #[test]
    fn an_event_does_not_begin_long_before_the_movement() {
        let mut b = Bench::new(settings());
        for _ in 0..60 {
            b.step(&[see(Object::Car, 0.8, 0.1, 0.4)]);
        }
        // Nothing moves, so the parked car is now looked at only every ten seconds.
        for _ in 0..30 {
            b.step(&[see(Object::Car, 0.8, 0.1, 0.4)]);
            b.ms += 9_800;
        }
        assert!(b.events.is_empty());
        let leaves = b.ms;
        for i in 0..20 {
            b.step(&[see(Object::Car, 0.8, 0.1 + i as f32 * 0.03, 0.4)]);
        }
        let early = 1_000_000 + leaves - b.events[&1].start_ms;
        assert!((0..=HISTORY_MS).contains(&early), "{early} ms early");
    }

    #[test]
    fn people_who_meet_keep_their_identity() {
        let mut b = Bench::new(settings());
        for i in 0..30 {
            let x = i as f32 * 0.03;
            b.step(&[
                see(Object::Person, 0.8, x, 0.4),
                see(Object::Person, 0.8, 0.87 - x, 0.45),
            ]);
        }
        b.quiet(4);
        assert_eq!(b.events.len(), 2);
        let ways = |id| {
            let xs: Vec<f32> = b
                .points
                .iter()
                .filter(|p| p.0 == id)
                .map(|p| p.1.area.x)
                .collect();
            (xs[0], xs[xs.len() - 1])
        };
        let (a, c) = (ways(1), ways(2));
        assert!(
            (a.1 - a.0).abs() > 0.8 && (c.1 - c.0).abs() > 0.8,
            "{a:?} {c:?}"
        );
    }

    #[test]
    fn a_fast_car_is_followed() {
        let mut b = Bench::new(settings());
        // It moves by more than its own length from picture to picture.
        for i in 0..7 {
            b.step(&[see(Object::Car, 0.8, 0.02 + i as f32 * 0.13, 0.4)]);
        }
        b.quiet(4);
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.points.len(), 7);
    }

    #[test]
    fn parked_cars_are_not_events_until_they_leave() {
        let mut b = Bench::new(settings());
        for i in 0..300 {
            // The box trembles and sometimes the model misses the car.
            let tremble = (i % 3) as f32 * 0.005;
            let car = see(Object::Car, 0.8, 0.4 + tremble, 0.4);
            b.step(if i % 7 == 0 {
                &[]
            } else {
                std::slice::from_ref(&car)
            });
        }
        assert!(b.events.is_empty());
        assert!(!b.tracker.wants_look(b.ms));
        for i in 0..10 {
            b.step(&[see(Object::Car, 0.8, 0.4 + i as f32 * 0.05, 0.4)]);
        }
        b.quiet(4);
        assert_eq!(b.events.len(), 1);
    }

    #[test]
    fn an_arriving_car_ends_its_event_when_parked() {
        let mut b = Bench::new(settings());
        for i in 0..400 {
            let x = (0.1 + i as f32 * 0.04).min(0.5);
            b.step(&[see(Object::Car, 0.8, x, 0.4)]);
        }
        assert_eq!(b.events.len(), 1);
        let e = &b.events[&1];
        let length = e.end_ms.unwrap() - e.start_ms;
        assert!((60_000..65_000).contains(&length), "{length}");
    }

    #[test]
    fn a_standing_person_is_noticed_once() {
        let mut b = Bench::new(settings());
        for _ in 0..500 {
            b.step(&[see(Object::Person, 0.8, 0.4, 0.4)]);
        }
        assert_eq!(b.events.len(), 1);
        assert!(b.events[&1].end_ms.is_some());
    }

    #[test]
    fn what_was_never_seen_moving_has_to_be_surer() {
        let mut b = Bench::new(settings());
        let score = 0.7; // enough for somebody who moves
        for _ in 0..100 {
            b.step(&[see(Object::Person, score, 0.4, 0.4)]);
        }
        assert!(b.events.is_empty());
        for i in 0..5 {
            b.step(&[see(Object::Person, score, 0.4 + i as f32 * 0.02, 0.4)]);
        }
        assert_eq!(b.events.len(), 1);
    }

    #[test]
    fn who_moves_after_a_rest_continues_the_event_but_a_parked_car_does_not() {
        for (object, events) in [(Object::Person, 1), (Object::Car, 2)] {
            let mut b = Bench::new(settings());
            let mut x = 0.1;
            for _ in 0..2 {
                for _ in 0..10 {
                    x += 0.02;
                    b.step(&[see(object, 0.8, x, 0.4)]);
                }
                for _ in 0..90 * 5 {
                    b.step(&[see(object, 0.8, x, 0.4)]);
                }
                assert!(b.events.values().all(|e| e.end_ms.is_some()));
            }
            assert_eq!(b.events.len(), events, "{object:?}");
        }
    }

    #[test]
    fn a_long_evening_is_not_one_event() {
        let mut b = Bench::new(settings());
        for part in 0..40 {
            let x = 0.4 + (part % 2) as f32 * 0.05;
            for _ in 0..90 * 5 {
                b.step(&[see(Object::Person, 0.8, x, 0.4)]);
            }
        }
        assert_eq!(b.events.len(), 2);
    }

    #[test]
    fn flashes_and_doubts_are_not_events() {
        let mut b = Bench::new(settings());
        b.step(&[see(Object::Person, 0.9, 0.1, 0.1)]);
        b.quiet(4);
        for i in 0..20 {
            // Never certain enough for this camera.
            b.step(&[see(Object::Dog, 0.55, i as f32 * 0.03, 0.4)]);
        }
        b.quiet(4);
        assert!(b.events.is_empty());
    }

    #[test]
    fn a_person_taken_for_a_dog_is_one_person() {
        let mut b = Bench::new(settings());
        for i in 0..20 {
            let object = if i < 2 || i == 9 {
                Object::Dog
            } else {
                Object::Person
            };
            b.step(&[see(object, 0.8, 0.1 + i as f32 * 0.02, 0.4)]);
        }
        b.quiet(4);
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].object, Object::Person);
        assert_eq!(b.events[&1].start_ms, 1_000_200);
    }

    #[test]
    fn a_part_of_a_person_is_not_another_person() {
        let mut b = Bench::new(settings());
        let part = |x: f32| {
            let mut part = see(Object::Person, 0.7, x, 0.5);
            part.area.h = 0.1;
            part
        };
        for i in 0..30 {
            let x = 0.1 + i as f32 * 0.01;
            b.step(&[see(Object::Person, 0.9, x, 0.4), part(x)]);
        }
        assert_eq!(b.events.len(), 1);
        // When the two part, it was somebody else after all.
        for i in 0..10 {
            let x = 0.4 + i as f32 * 0.02;
            b.step(&[see(Object::Person, 0.9, 0.4, 0.4), part(x)]);
        }
        assert_eq!(b.events.len(), 2);
    }

    #[test]
    fn two_people_side_by_side_are_two() {
        let mut b = Bench::new(settings());
        for i in 0..20 {
            let x = 0.1 + i as f32 * 0.01;
            b.step(&[
                see(Object::Person, 0.9, x, 0.4),
                see(Object::Person, 0.8, x + 0.04, 0.42),
            ]);
        }
        assert_eq!(b.events.len(), 2);
    }

    #[test]
    fn a_dog_on_a_leash_is_not_its_owner() {
        let mut b = Bench::new(settings());
        for i in 0..20 {
            let x = 0.1 + i as f32 * 0.02;
            let area = Area {
                x: x + 0.05,
                y: 0.5,
                w: 0.08,
                h: 0.1,
            };
            let dog = Detection {
                object: Object::Dog,
                score: 0.8,
                as_car: 0.0,
                area,
            };
            b.step(&[see(Object::Person, 0.8, x, 0.4), dog]);
        }
        let objects: Vec<_> = b.events.values().map(|e| e.object).collect();
        assert_eq!(objects, [Object::Person, Object::Dog]);
    }

    #[test]
    fn what_is_too_small_makes_no_event_until_it_comes_closer() {
        let mut b = Bench::new(CameraDetect {
            min_size: 0.3,
            ..settings()
        });
        // Those in the tests are 0.2 high.
        for i in 0..15 {
            b.step(&[see(Object::Person, 0.8, 0.1 + i as f32 * 0.02, 0.4)]);
        }
        assert!(b.events.is_empty());
        for i in 0..8 {
            let mut closer = see(Object::Person, 0.8, 0.4 + i as f32 * 0.01, 0.4);
            closer.area.h = 0.35;
            b.step(&[closer]);
        }
        assert_eq!(b.events.len(), 1);
    }

    #[test]
    fn masks_and_zones_go_by_the_feet() {
        let top = Polygon(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 0.5], [0.0, 0.5]]);
        let bottom = Polygon(vec![[0.0, 0.7], [1.0, 0.7], [1.0, 1.0], [0.0, 1.0]]);
        let zone = Zone {
            name: "yard".into(),
            area: bottom,
            stay_s: 0.0,
            size_m: None,
            scale: None,
        };
        let patient = CameraDetect {
            zones: vec![Zone {
                stay_s: 5.0,
                size_m: None,
                scale: None,
                ..zone.clone()
            }],
            only_zones: true,
            ..settings()
        };
        let limited = CameraDetect {
            masks: vec![top],
            zones: vec![zone],
            only_zones: true,
            ..settings()
        };
        let walk = |b: &mut Bench, y: f32| {
            for i in 0..15 {
                b.step(&[see(Object::Person, 0.8, 0.1 + i as f32 * 0.04, y)]);
            }
            b.quiet(4);
        };
        let mut b = Bench::new(limited);
        walk(&mut b, 0.2); // feet at 0.4, masked
        walk(&mut b, 0.4); // feet at 0.6, outside the zone
        assert!(b.events.is_empty());
        walk(&mut b, 0.6); // feet at 0.8
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].zones, ["yard"]);
        walk(&mut b, 0.8); // so close that the feet are below the picture
        assert_eq!(b.events.len(), 2);

        // Five pictures per second: three seconds are too short, six are not.
        let mut b = Bench::new(patient);
        walk(&mut b, 0.6);
        assert!(b.events.is_empty());
        for i in 0..30 {
            b.step(&[see(Object::Person, 0.8, 0.1 + i as f32 * 0.02, 0.6)]);
        }
        assert_eq!(b.events[&1].zones, ["yard"]);
    }

    #[test]
    fn a_thing_that_is_never_there_does_not_hide_the_others() {
        let place = Polygon(vec![[0.0, 0.5], [0.5, 0.5], [0.5, 1.0], [0.0, 1.0]]);
        let mut b = Bench::new(CameraDetect {
            ignore: vec![config::Ignored {
                objects: vec![Object::Car],
                area: place,
            }],
            ..settings()
        });
        let come = |b: &mut Bench, object, x: f32| {
            for i in 0..15 {
                b.step(&[see(object, 0.8, x + i as f32 * 0.02, 0.4)]);
            }
            b.quiet(4);
        };
        come(&mut b, Object::Car, 0.05);
        assert!(b.events.is_empty());
        come(&mut b, Object::Person, 0.05);
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].object, Object::Person);
        come(&mut b, Object::Car, 0.6);
        assert_eq!(b.events.len(), 2);
    }

    #[test]
    fn who_comes_back_to_the_same_door_continues_the_event() {
        let mut b = Bench::new(settings());
        let stand = |b: &mut Bench, x: f32, pictures: i32| {
            for i in 0..pictures {
                let x = x + (i % 10) as f32 * 0.004;
                b.step(&[see(Object::Person, 0.8, x, 0.4)]);
            }
        };
        stand(&mut b, 0.1, 20);
        b.quiet(15);
        assert!(b.events[&1].end_ms.is_some());
        stand(&mut b, 0.1, 20);
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].end_ms, None);
        assert_eq!(b.events[&1].start_ms, 1_000_200);
        b.quiet(15);
        assert_eq!(b.events[&1].end_ms, Some(1_023_000));
        // Elsewhere it is somebody else.
        stand(&mut b, 0.7, 20);
        assert_eq!(b.events.len(), 2);
    }

    #[test]
    fn it_is_told_in_which_zones_somebody_is_now() {
        let whole = |name: &str, from: f32, stay_s| Zone {
            name: name.into(),
            area: Polygon(vec![[from, 0.0], [1.0, 0.0], [1.0, 1.0], [from, 1.0]]),
            stay_s,
            size_m: None,
            scale: None,
        };
        let mut b = Bench::new(CameraDetect {
            zones: vec![whole("yard", 0.4, 0.0), whole("bench", 0.6, 6.0)],
            ..settings()
        });
        let person = |x: f32| [see(Object::Person, 0.8, x, 0.4)];
        let stand = |b: &mut Bench, x: f32, pictures: i32| {
            for i in 0..pictures {
                b.step(&person(x + (i % 10) as f32 * 0.004));
            }
        };
        let told = |b: &mut Bench| -> Vec<String> {
            let told = std::mem::take(&mut b.inside);
            told.into_iter()
                .map(|(_, _, zones)| zones.join(" "))
                .collect()
        };
        // The feet are 0.05 further to the right.
        for i in 0..14 {
            b.step(&person(0.1 + i as f32 * 0.02));
        }
        assert_eq!(told(&mut b), ["yard"]);
        // To and fro over the edge within a second is no coming and going.
        for x in [0.34, 0.36, 0.34, 0.36] {
            b.step(&person(x));
        }
        assert!(told(&mut b).is_empty());
        for i in 0..15 {
            b.step(&person(0.36 + i as f32 * 0.02));
        }
        stand(&mut b, 0.64, 40);
        assert_eq!(told(&mut b), ["yard bench"]);
        for i in 0..20 {
            b.step(&person(0.62 - i as f32 * 0.025));
        }
        stand(&mut b, 0.14, 10);
        assert_eq!(told(&mut b), ["yard", ""]);
        assert_eq!(b.events.len(), 1);

        // It ends without a word about the zone, because the end says it. Once it is back,
        // its place is told anew.
        for i in 0..15 {
            b.step(&person(0.14 + i as f32 * 0.02));
        }
        // Entering again counts after a second.
        assert!(told(&mut b).is_empty());
        stand(&mut b, 0.42, 5);
        assert_eq!(told(&mut b), ["yard"]);
        b.quiet(5);
        assert!(b.events[&1].end_ms.is_some() && told(&mut b).is_empty());
        stand(&mut b, 0.42, 20);
        assert_eq!((b.events.len(), b.events[&1].end_ms), (1, None));
        assert_eq!(told(&mut b), ["yard"]);

        // Who was on the bench for long enough and is hidden for a moment does not have to
        // stay so long again.
        for i in 0..12 {
            b.step(&person(0.42 + i as f32 * 0.02));
        }
        stand(&mut b, 0.64, 40);
        assert_eq!(told(&mut b), ["yard bench"]);
        b.quiet(5);
        assert!(b.events[&1].end_ms.is_some());
        stand(&mut b, 0.64, 20);
        assert_eq!((b.events.len(), b.events[&1].end_ms), (1, None));
        assert_eq!(told(&mut b), ["yard bench"]);
        assert_eq!(b.events[&1].zones.last().unwrap(), "bench");
    }

    #[test]
    fn zones_stay_in_the_order_in_which_they_were_entered() {
        let side = |name: &str, x: f32| Zone {
            name: name.into(),
            area: Polygon(vec![[x, 0.0], [x + 0.2, 0.0], [x + 0.2, 1.0], [x, 1.0]]),
            stay_s: 0.0,
            size_m: None,
            scale: None,
        };
        let mut b = Bench::new(CameraDetect {
            // The settings have them the other way round.
            zones: vec![side("yard", 0.25), side("street", 0.05)],
            ..settings()
        });
        let walk = |b: &mut Bench, from: f32| {
            for i in 0..15 {
                b.step(&[see(Object::Person, 0.8, from + i as f32 * 0.005, 0.4)]);
            }
        };
        walk(&mut b, 0.12);
        assert_eq!(b.events[&1].zones, ["street"]);
        // Behind the post of the gate nobody sees anything for a while.
        b.quiet(15);
        assert!(b.events[&1].end_ms.is_some());
        walk(&mut b, 0.21);
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].zones, ["street", "yard"]);
    }

    #[test]
    fn events_of_vehicles_get_the_highest_speed() {
        let road = CameraDetect {
            // Seen from right above: the picture is 100 m wide.
            zones: vec![Zone {
                name: "road".into(),
                area: Polygon(vec![[0.2, 0.1], [0.8, 0.1], [0.8, 0.9], [0.2, 0.9]]),
                stay_s: 0.0,
                size_m: Some([60.0, 40.0]),
                scale: None,
            }],
            ..settings()
        };
        let drive = |b: &mut Bench, object, metres_per_s: f32, seconds: f32| {
            let mut x = 0.05;
            for i in 0..(seconds * 5.0) as i32 {
                // It brakes in the end, which does not make it slower.
                x += metres_per_s / 100.0 / if i > 30 { 10.0 } else { 5.0 };
                b.step(&[see(object, 0.8, x, 0.4)]);
            }
        };
        let mut b = Bench::new(road.clone());
        drive(&mut b, Object::Car, 10.0, 7.0);
        let speed = b.events[&1].speed.clone().unwrap();
        assert!((speed.kmh - 36.0).abs() < 0.5, "{speed:?}");
        assert_eq!(speed.zone, "road");
        b.quiet(5);
        assert_eq!(b.events[&1].speed, Some(speed));

        // A cyclist is out of sight before one and a half seconds are over.
        let mut b = Bench::new(road.clone());
        drive(&mut b, Object::Bicycle, 10.0, 2.2);
        assert_eq!(b.events[&1].speed, None);
        b.quiet(5);
        let speed = b.events[&1].speed.clone().unwrap();
        assert!((speed.kmh - 36.0).abs() < 0.5, "{speed:?}");

        let mut b = Bench::new(road);
        drive(&mut b, Object::Person, 5.0, 7.0);
        assert_eq!((b.events.len(), b.events[&1].speed.is_none()), (1, true));
    }

    #[test]
    fn who_comes_in_and_goes_out_again_was_in_the_first_zone_twice() {
        let side = |name: &str, from: f32, to: f32| Zone {
            name: name.into(),
            area: Polygon(vec![[from, 0.0], [to, 0.0], [to, 1.0], [from, 1.0]]),
            stay_s: 0.0,
            size_m: None,
            scale: None,
        };
        let mut b = Bench::new(CameraDetect {
            zones: vec![
                side("yard", 0.5, 1.0),
                side("street", 0.0, 0.5),
                // Around both, so nobody leaves it.
                side("all", 0.0, 1.0),
            ],
            ..settings()
        });
        let mut at = |feet: f32| b.step(&[see(Object::Person, 0.8, feet - 0.05, 0.4)]);
        (0..20).for_each(|i| at(0.2 + i as f32 * 0.03)); // to 0.77
        (0..20).for_each(|i| at(0.77 - i as f32 * 0.03)); // and back
        // At the edge between them it goes nowhere.
        (0..12).for_each(|i| at(0.2 + i as f32 * 0.025)); // to 0.475
        (0..20).for_each(|i| at(if i % 2 == 0 { 0.49 } else { 0.51 }));
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].zones, ["street", "all", "yard", "street"]);
    }

    #[test]
    fn a_zone_that_is_new_is_told_after_a_long_way_too() {
        let side = |name: &str, from: f32, to: f32| Zone {
            name: name.into(),
            area: Polygon(vec![[from, 0.0], [to, 0.0], [to, 1.0], [from, 1.0]]),
            stay_s: 0.0,
            size_m: None,
            scale: None,
        };
        let mut b = Bench::new(CameraDetect {
            zones: vec![
                side("path", 0.0, 0.4),
                side("grass", 0.4, 0.6),
                side("pool", 0.6, 1.0),
            ],
            ..settings()
        });
        let mut at = |feet: f32| b.step(&[see(Object::Person, 0.8, feet - 0.05, 0.4)]);
        for _ in 0..WAY {
            (0..8).for_each(|i| at(0.36 + i as f32 * 0.01));
            (0..8).for_each(|i| at(0.43 - i as f32 * 0.01));
        }
        (0..12).for_each(|i| at(0.36 + i as f32 * 0.03));
        assert_eq!(b.events.len(), 1);
        let zones = &b.events[&1].zones;
        assert_eq!(zones.last().unwrap(), "pool");
        assert!(zones.len() <= WAY + 1, "{}", zones.len());
    }

    #[test]
    fn who_is_hidden_for_a_moment_has_not_walked_through_the_zones() {
        let zone = |name: &str| Zone {
            name: name.into(),
            area: Polygon(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
            stay_s: 0.0,
            size_m: None,
            scale: None,
        };
        let mut b = Bench::new(CameraDetect {
            zones: vec![zone("yard"), zone("door")],
            ..settings()
        });
        for from in [0.12, 0.2] {
            for i in 0..15 {
                b.step(&[see(Object::Person, 0.8, from + i as f32 * 0.005, 0.4)]);
            }
            b.quiet(8);
        }
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].zones, ["yard", "door"]);
    }

    #[test]
    fn who_comes_later_through_the_same_door_is_new() {
        let mut b = Bench::new(settings());
        for _ in 0..2 {
            for i in 0..20 {
                b.step(&[see(Object::Person, 0.8, 0.1 + i as f32 * 0.02, 0.4)]);
            }
            // The one who went to the other side is still away.
            b.quiet(10);
        }
        assert_eq!(b.events.len(), 2);
        b.quiet(60);
        for i in 0..20 {
            b.step(&[see(Object::Person, 0.8, 0.48 - i as f32 * 0.02, 0.4)]);
        }
        assert_eq!(b.events.len(), 3);
    }

    #[test]
    fn a_coat_is_taken_for_a_person_only_once() {
        let mut b = Bench::new(settings());
        let coat = see(Object::Person, 0.8, 0.4, 0.4);
        for _ in 0..12 {
            for _ in 0..30 {
                b.step(std::slice::from_ref(&coat));
            }
            // The model does not see it for ten minutes.
            b.quiet(600);
        }
        assert_eq!(b.events.len(), 1);
        // A person who walks past the coat is seen.
        for i in 0..20 {
            b.step(&[see(Object::Person, 0.8, 0.3 + i as f32 * 0.02, 0.4)]);
        }
        assert_eq!(b.events.len(), 2);
        // Long afterwards the place is forgotten.
        b.quiet(4);
        b.quiet(3_700);
        for _ in 0..30 {
            b.step(std::slice::from_ref(&coat));
        }
        assert_eq!(b.events.len(), 3);
    }

    #[test]
    fn stopping_ends_open_events() {
        let mut b = Bench::new(settings());
        for i in 0..10 {
            b.step(&[see(Object::Cat, 0.8, 0.1 + i as f32 * 0.03, 0.4)]);
        }
        let rest = b.tracker.finish();
        b.keep(rest);
        assert_eq!(b.events[&1].end_ms, Some(1_002_000));
        assert!(b.tracker.finish().changes.is_empty());
    }

    #[test]
    fn a_short_loss_of_the_connection_does_not_split_an_event() {
        let mut b = Bench::new(settings());
        let walk = |b: &mut Bench, from: f32| {
            for i in 0..10 {
                b.step(&[see(Object::Person, 0.8, from + i as f32 * 0.01, 0.4)]);
            }
        };
        walk(&mut b, 0.3);
        let update = b.tracker.lost();
        b.keep(update);
        assert!(
            b.events[&1].end_ms.is_some(),
            "nobody knows how long it takes"
        );
        b.ms += 2_000;
        walk(&mut b, 0.4);
        assert_eq!(b.events.len(), 1);
        assert_eq!(b.events[&1].end_ms, None);
        // After a longer one it may be anybody.
        let update = b.tracker.lost();
        b.keep(update);
        b.ms += 40_000;
        walk(&mut b, 0.5);
        assert_eq!(b.events.len(), 2);
    }

    #[test]
    fn who_comes_back_is_looked_at_again() {
        let mut b = Bench::new(settings());
        let walk = |b: &mut Bench, steps: std::ops::Range<i32>| {
            for i in steps {
                let x = 0.4 + 0.1 * (i as f32 / 5.0).sin();
                b.step(&[see(Object::Person, 0.8, x, 0.4)]);
            }
        };
        walk(&mut b, 0..200);
        let before = b.sights.len();
        b.quiet(5);
        assert!(b.events[&1].end_ms.is_some());
        walk(&mut b, 200..210);
        assert_eq!((b.events.len(), b.events[&1].end_ms), (1, None));
        // It can be somebody else than the language model has seen.
        assert_eq!(b.sights.len(), before + 2);
    }
}
