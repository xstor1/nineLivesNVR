//! Number plates of vehicles, faces and figures of people, cats and dogs.
//!
//! Events are looked at afterwards, in the recording, which has many times more
//! pixels than the substream. So nothing is decoded in full size all the time, and
//! none of it can disturb the detection.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use config::Object;
use events::{Area, Event, Events, FaceSeen, Look, People, PlateSeen, Point, plain_plate};
use gpu::Runtime;
use recognise::{
    ALIKE, Face, Faces, Figures, LEAST_FACE, Pet, Pets, Photo, Plate, Plates, Scene, likeness,
    own_traits,
};
use tracing::{info, warn};

use crate::learn::same_file;
use crate::queue::lock;
use crate::sharp::Recording;
use crate::state::State;
use crate::thumbnail::part;

const IDLE: Duration = Duration::from_secs(1);
/// While faces from before are measured, which takes about as long for each.
const SHORT: Duration = Duration::from_millis(50);
/// Time until the first look. The recorder has written it by then, and there is
/// something to see.
const AFTER_MS: i64 = 5_000;
/// Older events are left alone when somebody switches this on or it was off.
const BACK_MS: i64 = 3_600_000;
/// People are looked at from head to foot so long after they were there, when there is
/// nothing else to do. A week is what somebody looks through.
const PAST_MS: i64 = 7 * 86_400_000;
/// Moments of a person that are looked at for that. The most that was measured.
const FIGURE_MOMENTS: usize = 4;
/// Pictures in one look at an event.
const MOST_MOMENTS: usize = 6;
/// Further ones once an event has ended and its face still has no name. With them 28
/// instead of 22 of 52 people were recognised, see
/// `docs/reports/2026-12-24-names-for-faces.md`.
const MORE_MOMENTS: usize = 11;
/// How similar a face has to be then, which is more than [`ALIKE`]: each further look is
/// one more chance for a wrong name. With the same limit, 18 instead of 10 of 52 people
/// nobody had named got the name of somebody else, with this one 11.
const ALIKE_LATER: f32 = 0.3;
/// Closer to each other nothing changes.
const MOMENT_MS: i64 = 500;
/// How often it is counted how many events wait.
const COUNT_EVERY: Duration = Duration::from_secs(10);
/// Two objects that share this much of their area are the same one found twice.
const SAME: f32 = 0.8;
/// Space around the object, relative to its size: the recording is not exactly at
/// the same moment.
const MARGIN: f32 = 0.12;
const LONGEST: f32 = 1600.0;
/// Two readings that agree this much are enough.
const SETTLED: f32 = 1.7;
/// A single one has to be this certain.
const SINGLE: f32 = 0.9;
/// Pictures given by people may show smaller faces. They know who it is.
const LEAST_GIVEN: f32 = 18.0;
/// Quality from which on a face is compared. Poor faces of strangers resemble
/// each other, and so they resemble everybody.
const COMPARED: f32 = 0.5;
/// Quality from which on a face is put together with the others of its event.
const MIXED: f32 = 0.3;

/// How similar somebody has to be.
#[derive(Debug, Clone, Copy)]
struct Limits {
    alike: f32,
    /// If nobody else has a name, so that there is nobody to compare with.
    alone: f32,
    /// The second most similar one has to be so much less similar.
    apart: f32,
    /// No more pictures are needed.
    certain: f32,
    /// All faces have something in common that says nothing.
    own_traits: bool,
}

/// No stranger was so similar that it would be certain.
const PEOPLE: Limits = Limits {
    alike: ALIKE,
    alone: ALIKE,
    apart: 0.1,
    certain: 0.45,
    own_traits: true,
};
/// With one name only, every other cat of the house would get it at the lower limit: 41 of
/// 100 did, and 7 at the higher one. Among several the most similar one is right, and
/// strange cats stay below. See `docs/reports/2026-12-26-cats-and-dogs.md`.
const PETS: Limits = Limits {
    alike: 0.65,
    alone: 0.75,
    apart: 0.05,
    certain: 0.85,
    own_traits: false,
};

pub struct Observer {
    pub path: PathBuf,
    /// Names given by people.
    pub known: PathBuf,
    pub state: Arc<State>,
    pub stop: Arc<AtomicBool>,
    pub settings: config::Recognise,
    /// Cameras on which something may be recognised.
    pub cameras: HashSet<String>,
    pub recording: Arc<Recording>,
    /// Number of the event that is being looked at, or 0. If that ends in a crash, it
    /// is not tried again.
    pub doing: AtomicI64,
    /// People can be found again by their figure. Not on cameras that are left out above.
    pub figures: bool,
    /// The same as `doing` for figures.
    pub figuring: AtomicI64,
}

/// The models. One that is not wanted takes no memory.
struct Experts {
    plates: Option<Plates>,
    faces: Option<Faces>,
    pets: Option<Pets>,
    figures: Option<Figures>,
}

/// Numbers of a face and whose it is.
type Sample = (i64, Vec<f32>);

/// The faces, or the cats and dogs, that people have given a name.
struct Named {
    limits: Limits,
    given: Vec<Sample>,
    /// One for each person. What the faces of one person have in common stays, and
    /// what the light and the camera did to a single one does not.
    average: Vec<Sample>,
}

impl Limits {
    fn traits(&self, numbers: &[f32]) -> Vec<f32> {
        if self.own_traits {
            own_traits(numbers)
        } else {
            numbers.to_vec()
        }
    }
}

impl Named {
    fn new(limits: Limits, given: Vec<Sample>) -> Self {
        // Another model may have given another count of numbers.
        let mut sums: HashMap<(i64, usize), Vec<f32>> = HashMap::new();
        for (i, (person, face)) in given.iter().enumerate() {
            if given[..i].contains(&given[i]) {
                continue;
            }
            let sum = sums
                .entry((*person, face.len()))
                .or_insert_with(|| vec![0.0; face.len()]);
            add(sum, &limits.traits(face), 1.0);
        }
        let average = sums
            .into_iter()
            .filter_map(|((person, _), mut sum)| to_length_1(&mut sum).then_some((person, sum)));
        Self {
            limits,
            average: average.collect(),
            given,
        }
    }

    /// Whose face it is and how similar the most similar person is.
    fn who(&self, face: &[f32], quality: f32) -> (Option<i64>, f32) {
        // Somebody has said it about this very face, so there is nothing to compare.
        if let Some((person, _)) = self.given.iter().rev().find(|(_, s)| s == face) {
            return (Some(*person), 1.0);
        }
        let limits = &self.limits;
        let face = &limits.traits(face);
        let mut best = (None, -1.0);
        let mut second = -1.0;
        for (person, average) in &self.average {
            let likeness = likeness(average, face);
            if likeness > best.1 {
                second = best.1;
                best = (Some(*person), likeness);
            } else if likeness > second {
                second = likeness;
            }
        }
        let alike = if self.average.iter().all(|(p, _)| Some(*p) == best.0) {
            limits.alone
        } else {
            limits.alike
        };
        if quality < COMPARED || best.1 < alike || best.1 - second < limits.apart {
            best.0 = None;
        }
        best
    }
}

fn add(sum: &mut [f32], numbers: &[f32], weight: f32) {
    sum.iter_mut()
        .zip(numbers)
        .for_each(|(s, n)| *s += weight * n);
}

/// `false` if nothing is left of it.
fn to_length_1(sum: &mut [f32]) -> bool {
    let length = likeness(sum, sum).sqrt();
    sum.iter_mut().for_each(|s| *s /= length.max(1e-3));
    length > 1e-3
}

/// The faces of one event. It is one person, and a single picture is often seen from the
/// side or blurred, so their numbers are put together. People see the best picture.
#[derive(Default)]
struct Mix {
    best: Option<FaceSeen>,
    sum: Vec<f32>,
}

impl Mix {
    fn add(&mut self, new: FaceSeen) {
        let weight = new.quality.max(0.01);
        if let Some(best) = &mut self.best {
            let same_model = self.sum.len() == new.vector.len();
            if same_model && best.quality >= MIXED && new.quality >= MIXED {
                add(&mut self.sum, &new.vector, weight);
                if new.quality > best.quality {
                    *best = new;
                }
                best.vector.clone_from(&self.sum);
                to_length_1(&mut best.vector);
                return;
            }
            if best.quality >= new.quality {
                return;
            }
        }
        self.sum = new.vector.iter().map(|v| v * weight).collect();
        self.best = Some(new);
    }
}

fn shared(a: &Area, b: &Area) -> f32 {
    let side = |a: f32, w: f32, b: f32, v: f32| ((a + w).min(b + v) - a.max(b)).max(0.0);
    let both = side(a.x, a.w, b.x, b.w) * side(a.y, a.h, b.y, b.h);
    both / (a.w * a.h + b.w * b.h - both).max(f32::EPSILON)
}

/// The moments that promise most: large, whole, and spread over the event. Those that
/// were looked at before are left out, as the same picture proves nothing new.
fn moments(event: &Event, points: &[Point], before: &[i64], most: usize) -> Vec<(i64, Area)> {
    let promise = |a: &Area| {
        let edge = |start: f32, size: f32| start < 0.005 || start + size > 0.995;
        let cut = edge(a.x, a.w) || edge(a.y, a.h);
        a.w * a.h * if cut { 0.6 } else { 1.0 }
    };
    let new = |ms: i64| before.iter().all(|b| (b - ms).abs() > MOMENT_MS);
    let points: Vec<_> = points.iter().filter(|p| new(p.time_ms)).collect();
    let mut found = Vec::new();
    if new(event.best_ms) {
        found.push((event.best_ms, event.area));
    }
    let parts = most - 1;
    for part in 0..parts {
        let of = |n: usize| n * points.len() / parts;
        let part = &points[of(part)..of(part + 1)];
        let best = part
            .iter()
            .max_by(|a, b| promise(&a.area).total_cmp(&promise(&b.area)));
        found.extend(best.map(|p| (p.time_ms, p.area)));
    }
    found.sort_by(|a, b| promise(&b.1).total_cmp(&promise(&a.1)));
    let mut apart: Vec<(i64, Area)> = Vec::new();
    for (ms, area) in found {
        if apart
            .iter()
            .all(|(other, _)| (other - ms).abs() > MOMENT_MS)
        {
            apart.push((ms, area));
        }
    }
    apart
}

/// Readings of one plate from several pictures.
#[derive(Default)]
struct Votes(Vec<(String, PlateSeen)>);

impl Votes {
    fn add(&mut self, seen: PlateSeen) {
        let plain = plain_plate(&seen.text);
        match self.0.iter_mut().find(|(text, ..)| *text == plain) {
            Some((_, best)) => {
                let votes = best.votes + seen.votes;
                if seen.sure > best.sure {
                    *best = seen;
                }
                best.votes = votes;
            }
            None => self.0.push((plain, seen)),
        }
    }
    fn settled(&self) -> bool {
        self.0.iter().any(|(_, seen)| seen.votes >= SETTLED)
    }
    fn result(self) -> Option<PlateSeen> {
        let seen = self.0.into_iter().map(|(_, seen)| seen);
        let best = seen.max_by(|a, b| a.votes.total_cmp(&b.votes))?;
        (best.votes >= SINGLE).then_some(best)
    }
}

/// Asks the models about pictures of an object.
struct Ask<P, L, F> {
    picture: P,
    plate: L,
    face: F,
}

/// Not yet at a time and without a name.
fn face_seen(face: Face) -> Result<FaceSeen> {
    Ok(FaceSeen {
        time_ms: 0,
        jpeg: crate::thumbnail::photo_jpeg(&face.picture)?,
        quality: face.quality(),
        vector: face.vector,
        person: None,
        likeness: 0.0,
    })
}

fn pet_seen(pet: Pet) -> Result<FaceSeen> {
    Ok(FaceSeen {
        time_ms: 0,
        jpeg: crate::thumbnail::photo_jpeg(&pet.picture)?,
        quality: pet.quality,
        vector: pet.vector,
        person: None,
        likeness: 0.0,
    })
}

/// What is known about an event after looking at some more moments. One that cannot
/// be looked at does not spoil the others. `more` are only for a face without a name,
/// and only until it has one. If they give none, the face stays as it was: all faces are
/// compared again later, and then nobody knows how often this one was looked at.
fn examine(
    moments: &[(i64, Area)],
    more: &[(i64, Area)],
    named: &Named,
    before: Look,
    mut ask: Ask<
        impl FnMut(i64, &Area) -> Result<Option<Scene>>,
        impl FnMut(&Scene) -> Result<Option<Plate>>,
        impl FnMut(&Scene) -> Result<Option<FaceSeen>>,
    >,
) -> (Look, Option<anyhow::Error>) {
    let mut look = before;
    let mut votes = Votes::default();
    look.plate.take().into_iter().for_each(|p| votes.add(p));
    let mut faces = Mix::default();
    look.face.take().into_iter().for_each(|f| faces.add(f));
    let mut problem = None;
    let mut without_name = None;
    // Moments with a reading, which count only if the readings are kept.
    let mut read = Vec::new();
    let first = moments.iter().map(|m| (m, false));
    for ((ms, area), further) in first.chain(more.iter().map(|m| (m, true))) {
        let nameless = |f: &FaceSeen| f.person.is_none() && f.quality >= MIXED;
        if further && !faces.best.as_ref().is_some_and(nameless) {
            break;
        }
        if further && without_name.is_none() {
            without_name.clone_from(&faces.best);
        }
        if votes.settled()
            || faces
                .best
                .as_ref()
                .is_some_and(|f| f.person.is_some() && f.likeness >= named.limits.certain)
        {
            break;
        }
        let mut at_moment = || -> Result<()> {
            let Some(scene) = (ask.picture)(*ms, area)? else {
                return Ok(());
            };
            if let Some(p) = (ask.plate)(&scene)? {
                let [x, y, w, h] = p.area;
                let around = [x - w * 0.1, y - h * 0.2, w * 1.2, h * 1.4];
                votes.add(PlateSeen {
                    time_ms: *ms,
                    jpeg: crate::thumbnail::photo_jpeg(&scene.photo.cut(around, 320))?,
                    text: p.text,
                    sure: p.sure,
                    votes: p.sure,
                });
                read.push(*ms);
            }
            if let Some(f) = (ask.face)(&scene)? {
                faces.add(FaceSeen { time_ms: *ms, ..f });
                if let Some(f) = &mut faces.best {
                    (f.person, f.likeness) = named.who(&f.vector, f.quality);
                    if further && f.likeness < ALIKE_LATER {
                        f.person = None;
                    }
                }
            }
            look.moments.push(*ms);
            Ok(())
        };
        if let Err(e) = at_moment() {
            problem = Some(e);
        }
    }
    look.face = match faces.best {
        Some(f) if f.person.is_none() && without_name.is_some() => without_name,
        best => best,
    };
    look.plate = votes.result();
    if look.plate.is_none() {
        look.moments.retain(|ms| !read.contains(ms));
    }
    (look, problem)
}

/// Faces that people have named, or cats and dogs, as numbers.
struct Album {
    pets: bool,
    /// Of the open database. After opening it anew all is compared again.
    version: Option<i64>,
    /// By the picture and its number. Nothing for a picture without a face.
    vectors: HashMap<(i64, u64), Option<Vec<f32>>>,
    named: Named,
    /// Events whose face somebody has deleted.
    refused: HashSet<(i64, i64)>,
}

impl Album {
    fn new(pets: bool) -> Self {
        Self {
            pets,
            version: None,
            vectors: HashMap::new(),
            named: Named::new(if pets { PETS } else { PEOPLE }, Vec::new()),
            refused: HashSet::new(),
        }
    }

    /// In events of these the album is looked up.
    fn objects(&self) -> &'static [Object] {
        if self.pets {
            &Object::PETS
        } else {
            &[Object::Person]
        }
    }

    /// Whether anything has changed.
    fn update(
        &mut self,
        people: &People,
        mut look: impl FnMut(&[u8]) -> Result<Option<Vec<f32>>>,
    ) -> Result<bool> {
        let version = people.version()?;
        if self.version == Some(version) {
            return Ok(false);
        }
        let key = |id: i64, jpeg: &[u8]| {
            let mut hasher = DefaultHasher::new();
            jpeg.hash(&mut hasher);
            (id, hasher.finish())
        };
        let pictures = people.pictures(self.pets)?;
        let there: HashSet<_> = pictures.iter().map(|(id, _, j)| key(*id, j)).collect();
        self.vectors.retain(|key, _| there.contains(key));
        let mut given = Vec::new();
        for (id, person, jpeg) in pictures {
            let vector = self.vectors.entry(key(id, &jpeg)).or_insert_with(|| {
                look(&jpeg).unwrap_or_else(|e| {
                    warn!("picture {id} cannot be used: {e:#}");
                    None
                })
            });
            if let Some(vector) = vector {
                given.push((person, vector.clone()));
            }
        }
        self.named = Named::new(self.named.limits, given);
        self.refused = people.refused()?;
        self.version = Some(version);
        Ok(true)
    }

    fn faceless(&self) -> Vec<i64> {
        let without = self.vectors.iter().filter(|(_, v)| v.is_none());
        let mut ids: Vec<_> = without.map(|((id, _), _)| *id).collect();
        ids.sort_unstable();
        ids
    }
}

/// How many events wait and how many waited in vain.
struct Queue {
    counted: Instant,
    /// Events that began before this moment have been counted if nobody looked.
    until_ms: i64,
}

impl Queue {
    fn count(&mut self, events: &Events, objects: &[Object], now: i64) -> Result<(u32, u32)> {
        let late = now - BACK_MS;
        let dropped = events.unlooked_count(objects, self.until_ms, late)?;
        self.until_ms = self.until_ms.max(late);
        self.counted = Instant::now();
        Ok((events.unlooked_count(objects, late, now)?, dropped))
    }
}

/// What may carry a face or a plate, or is an animal.
fn same_kind(object: Object) -> &'static [Object] {
    match object {
        Object::Person => &[Object::Person],
        // One is often taken for the other.
        Object::Cat | Object::Dog => &Object::PETS,
        _ => &[Object::Car, Object::Motorcycle, Object::Truck, Object::Bus],
    }
}

impl Observer {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn sleep(&self, time: Duration) {
        let until = Instant::now() + time;
        while !self.stopping() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }

    fn open(&self, runtime: &Runtime) -> Result<Experts> {
        let folder = &self.settings.model;
        let plates = self.settings.plates.then(|| Plates::open(runtime, folder));
        let faces = self.settings.faces.then(|| Faces::open(runtime, folder));
        let pets = self.settings.pets.then(|| Pets::open(runtime, folder));
        // Without it similar events are found as well, only not as well.
        let figures = self.figures.then(|| Figures::open(runtime, folder));
        let figures = figures.transpose().unwrap_or_else(|e| {
            warn!("people cannot be found by their figure: {e:#}");
            None
        });
        Ok(Experts {
            plates: plates.transpose()?,
            faces: faces.transpose()?,
            pets: pets.transpose()?,
            figures,
        })
    }

    pub fn run(&self, runtime: &Runtime) -> Result<()> {
        // Figures belong to searching.
        lock(&self.state.analyzer).recognise.wanted = self.settings.any();
        let mut experts = match self.open(runtime).context("nothing can be recognised") {
            Ok(experts) => experts,
            Err(e) => {
                warn!("{e:#}");
                lock(&self.state.analyzer).recognise.error = Some(format!("{e:#}"));
                return Ok(());
            }
        };
        lock(&self.state.analyzer).recognise.error = None;
        // Pictures of people are looked at once, however often the database is opened.
        let mut albums = [false, true].map(Album::new);
        let mut queue = Queue {
            counted: Instant::now(),
            until_ms: receive::now_ms() - BACK_MS,
        };
        // Problems with the database are temporary or are solved by the store.
        while !self.stopping() {
            if let Err(e) = self.watch(&mut experts, &mut albums, &mut queue) {
                warn!("cannot look at events: {e:#}");
                self.sleep(Duration::from_secs(10));
            }
        }
        Ok(())
    }

    /// Returns when a database was replaced or the process ends.
    fn watch(
        &self,
        experts: &mut Experts,
        albums: &mut [Album; 2],
        queue: &mut Queue,
    ) -> Result<()> {
        let same = same_file(&self.path)?;
        let mut events = Events::open(&self.path)?;
        // Made by the web server when the first name is given.
        let mut people: Option<People> = None;
        albums.iter_mut().for_each(|a| a.version = None);
        let crashed = self.doing.swap(0, Ordering::Relaxed);
        if crashed != 0 {
            let look = Look {
                ended: true,
                ..Look::default()
            };
            events.looked(crashed, &look)?;
        }
        if let Some(figures) = &experts.figures {
            let crashed = self.figuring.swap(0, Ordering::Relaxed);
            if events.use_figures(figures.source())? {
                info!("people are looked at from head to foot");
            } else if crashed != 0 {
                events.figured(crashed, &[])?;
            }
        }
        let mut objects = Vec::new();
        if experts.faces.is_some() {
            objects.extend(same_kind(Object::Person));
        }
        if experts.plates.is_some() {
            objects.extend(same_kind(Object::Car));
        }
        if experts.pets.is_some() {
            objects.extend(Object::PETS);
        }
        let mut unmeasured = events.unmeasured()?;
        let mut figured = Pause::default();
        while !self.stopping() && same()? {
            if let Some(faces) = &mut experts.faces
                && let Some(event) = unmeasured.pop()
                && let Some(face) = events.face(event)?
            {
                let found = Photo::from_jpeg(&face.jpeg).and_then(|p| faces.look(&p, LEAST_GIVEN));
                let quality = found.ok().flatten().map_or(0.0, |f| f.quality());
                events.measured(event, quality)?;
                if unmeasured.is_empty() {
                    // Without a quality none of them could be compared.
                    albums[0].version = None;
                }
            }
            if people.is_none() && self.known.exists() {
                people = Some(People::open_read_only(&self.known)?);
            }
            if let Some(people) = &people {
                self.compare(&mut events, people, experts, albums)?;
            }
            let now = receive::now_ms();
            if queue.counted.elapsed() >= COUNT_EVERY {
                let (waiting, dropped) = queue.count(&events, &objects, now)?;
                let mut analyzer = lock(&self.state.analyzer);
                analyzer.recognise.waiting = waiting;
                analyzer.recognise.dropped += u64::from(dropped);
            }
            let next = events.unlooked(&objects, now - BACK_MS, now - AFTER_MS)?;
            let Some((event, ended)) = next else {
                if unmeasured.is_empty()
                    && let Some(figures) = &mut experts.figures
                    && figured.is_over(Instant::now())
                {
                    if let Some(took) = self.figure(&mut events, figures, now)? {
                        self.sleep(took);
                        continue;
                    }
                    figured.begin(Instant::now());
                }
                self.sleep(if unmeasured.is_empty() { IDLE } else { SHORT });
                continue;
            };
            let started = Instant::now();
            let mut look = Look::default();
            if self.cameras.contains(&event.camera) {
                self.doing.store(event.id, Ordering::Relaxed);
                let (found, problem) = self.look(&events, &event, experts, albums);
                self.doing.store(0, Ordering::Relaxed);
                look = found;
                if let Some(e) = problem {
                    warn!(camera = %event.camera, "cannot look at all of event {}: {e:#}", event.id);
                }
            }
            if self.stopping() {
                // The rest is seen after the start.
                return Ok(());
            }
            look.ended = ended;
            events.looked(event.id, &look)?;
            let took = started.elapsed();
            {
                let mut analyzer = lock(&self.state.analyzer);
                let status = &mut analyzer.recognise;
                status.looked += 1;
                let found = u64::from(look.face.is_some());
                if Object::PETS.contains(&event.object) {
                    status.pets += found;
                } else {
                    status.faces += found;
                }
                status.plates += u64::from(look.plate.is_some());
                status.seconds += took.as_secs_f64();
            }
            // Never more than half of the time, however many events there are.
            self.sleep(took);
        }
        Ok(())
    }

    /// After somebody has given a name or taken it back, all faces and animals are compared
    /// again.
    fn compare(
        &self,
        events: &mut Events,
        people: &People,
        experts: &mut Experts,
        albums: &mut [Album; 2],
    ) -> Result<()> {
        let mut changed = false;
        for album in albums.iter_mut() {
            let pets = album.pets;
            let wanted = if pets {
                experts.pets.is_some()
            } else {
                experts.faces.is_some()
            };
            if !wanted {
                continue;
            }
            let look = |jpeg: &[u8]| {
                // On a small picture cut out of the scene the same face is not
                // always found again, and never with the same numbers.
                if let Some(numbers) = events.numbers_of(jpeg)? {
                    return Ok(Some(numbers));
                }
                let photo = Photo::from_jpeg(jpeg)?;
                if pets {
                    let model = experts.pets.as_mut();
                    return model.map(|p| p.whole(&photo)).transpose();
                }
                let Some(faces) = &mut experts.faces else {
                    return Ok(None);
                };
                Ok(faces.look(&photo, LEAST_GIVEN)?.map(|f| f.vector))
            };
            if !album.update(people, look)? {
                continue;
            }
            changed = true;
            for (event, start_ms) in &album.refused {
                events.forget_face(*event, *start_ms)?;
            }
            let who = |v: &[f32], quality| album.named.who(v, quality);
            let others = events.who_is_who(album.objects(), who)?;
            if others > 0 {
                info!("{others} faces or animals belong to somebody else now");
            }
        }
        if changed {
            let faceless = albums.iter().flat_map(Album::faceless).collect();
            lock(&self.state.analyzer).recognise.faceless = faceless;
        }
        Ok(())
    }

    /// Looks at one person from head to foot. Returns how long it took, or `None` if
    /// there is nobody left.
    fn figure(
        &self,
        events: &mut Events,
        figures: &mut Figures,
        now: i64,
    ) -> Result<Option<Duration>> {
        let Some(event) = events.unfigured(now - PAST_MS, now - AFTER_MS)? else {
            return Ok(None);
        };
        let started = Instant::now();
        let mut looks = Vec::new();
        if self.cameras.contains(&event.camera) {
            self.figuring.store(event.id, Ordering::Relaxed);
            let points = events.points(event.id)?;
            for (ms, area) in moments(&event, &points, &[], MOST_MOMENTS)
                .iter()
                .take(FIGURE_MOMENTS)
            {
                if self.stopping() {
                    // It is seen after the start.
                    return Ok(None);
                }
                let mut look = || -> Result<_> {
                    let Some(raw) = self.recording.picture(&event.camera, *ms)? else {
                        return Ok(None);
                    };
                    figures.look(&part(&raw, area, &[], 0.0, LONGEST)?)
                };
                match look() {
                    Ok(found) => looks.extend(found.map(|l| (*ms, l))),
                    Err(e) => {
                        warn!(camera = %event.camera, "cannot look at a person of event {}: {e:#}", event.id);
                    }
                }
            }
            self.figuring.store(0, Ordering::Relaxed);
        }
        events.figured(event.id, &looks)?;
        let took = started.elapsed();
        lock(&self.state.analyzer).search.seconds += took.as_secs_f64();
        Ok(Some(took))
    }

    fn look(
        &self,
        events: &Events,
        event: &Event,
        experts: &mut Experts,
        albums: &[Album; 2],
    ) -> (Look, Option<anyhow::Error>) {
        let person = event.object == Object::Person;
        let pet = Object::PETS.contains(&event.object);
        let album = &albums[usize::from(pet)];
        let refused = album.refused.contains(&(event.id, event.start_ms));
        let known = || -> Result<_> {
            let before = Look {
                ended: false,
                moments: events.looked_at(event.id)?,
                face: events.face(event.id)?,
                plate: events.plate(event.id)?,
            };
            Ok((before, events.points(event.id)?))
        };
        let (before, points) = match known() {
            Ok(known) => known,
            Err(e) => return (Look::default(), Some(e)),
        };
        let (plates, faces, pets) = (&mut experts.plates, &mut experts.faces, &mut experts.pets);
        let ask = Ask {
            picture: |ms, area: &Area| {
                if self.stopping() {
                    return Ok(None);
                }
                let mut others = events.others(event, same_kind(event.object), ms)?;
                others.retain(|o| shared(o, area) < SAME);
                let raw = self.recording.picture(&event.camera, ms)?;
                raw.map(|raw| part(&raw, area, &others, MARGIN, LONGEST))
                    .transpose()
            },
            plate: |scene: &Scene| match plates {
                Some(plates) if !person && !pet => plates.read(scene),
                _ => Ok(None),
            },
            face: |scene: &Scene| match (&mut *faces, &mut *pets) {
                _ if refused => Ok(None),
                (Some(faces), _) if person => {
                    let found = faces.look_at(scene, LEAST_FACE)?;
                    found.map(face_seen).transpose()
                }
                (_, Some(pets)) if pet => pets.look(scene)?.map(pet_seen).transpose(),
                _ => Ok(None),
            },
        };
        let first = moments(event, &points, &before.moments, MOST_MOMENTS);
        let mut more = Vec::new();
        if person && event.end_ms.is_some() {
            let mut seen = before.moments.clone();
            seen.extend(first.iter().map(|(ms, _)| *ms));
            more = moments(event, &points, &seen, MORE_MOMENTS);
        }
        examine(&first, &more, &album.named, before, ask)
    }
}

/// Looking for people without a figure reads all events of some days.
const NO_FIGURES: Duration = Duration::from_secs(20);

/// After nothing was found.
#[derive(Default)]
struct Pause(Option<Instant>);

impl Pause {
    fn begin(&mut self, now: Instant) {
        self.0 = Some(now);
    }
    fn is_over(&self, now: Instant) -> bool {
        self.0.is_none_or(|began| now >= began + NO_FIGURES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_nothing_was_found_nobody_asks_for_a_while() {
        let start = Instant::now();
        let mut pause = Pause::default();
        assert!(pause.is_over(start));
        pause.begin(start);
        assert!(!pause.is_over(start + Duration::from_secs(10)));
        assert!(pause.is_over(start + Duration::from_secs(30)));
    }

    fn point(time_ms: i64, x: f32, size: f32) -> Point {
        Point {
            time_ms,
            area: Area {
                x,
                y: 0.3,
                w: size,
                h: size,
            },
            score: 0.8,
        }
    }

    fn event(object: Object) -> Event {
        Event {
            id: 1,
            camera: "gate".into(),
            object,
            start_ms: 0,
            last_ms: 20_000,
            end_ms: None,
            score: 0.8,
            best_ms: 4_000,
            area: point(0, 0.3, 0.2).area,
            zones: vec![],
            speed: None,
            description: None,
            recognised: events::Recognised::default(),
        }
    }

    #[test]
    fn the_most_promising_moments_come_first() {
        let points: Vec<_> = (0..40)
            .map(|i| {
                let i = i as i64;
                // It comes closer and leaves through the left edge.
                point(i * 500, 0.8 - i as f32 * 0.02, 0.1 + i as f32 * 0.005)
            })
            .collect();
        let found = moments(&event(Object::Car), &points, &[], MOST_MOMENTS);
        assert!(found.len() <= MOST_MOMENTS && found.len() >= 4, "{found:?}");
        // Large and still whole.
        assert_eq!(found[0].0, 19_500);
        assert!(found.iter().any(|(ms, _)| *ms < 5_000));
        let mut times: Vec<_> = found.iter().map(|(ms, _)| *ms).collect();
        times.sort_unstable();
        assert!(times.windows(2).all(|t| t[1] - t[0] > 500), "{times:?}");
        assert_eq!(
            moments(&event(Object::Car), &[], &[], MOST_MOMENTS).len(),
            1
        );
        let cut = [point(9_000, 0.0, 0.25), point(9_100, 0.4, 0.22)];
        assert_eq!(
            moments(&event(Object::Car), &cut, &[], MOST_MOMENTS)[0].0,
            9_100
        );
        // The second time only pictures that are new.
        let again = moments(&event(Object::Car), &points, &times, MOST_MOMENTS);
        assert!(!again.is_empty());
        let near = |ms: i64| times.iter().any(|t| (t - ms).abs() <= 500);
        assert!(again.iter().all(|(ms, _)| !near(*ms)), "{again:?}");
        assert!(moments(&event(Object::Car), &cut, &[4_100, 9_050], MOST_MOMENTS).is_empty());
    }

    fn nobody() -> Named {
        Named::new(PEOPLE, Vec::new())
    }

    #[test]
    fn with_one_named_cat_the_other_one_does_not_get_its_name() {
        let turned = |by: f32| vec![by, (1.0 - by * by).sqrt()];
        let tom = (1, vec![1.0, 0.0]);
        let one = Named::new(PETS, vec![tom.clone()]);
        assert_eq!(one.who(&turned(0.7), 1.0), (None, 0.7));
        assert_eq!(one.who(&turned(0.8), 1.0).0, Some(1));
        // With two there is something to compare.
        let two = Named::new(PETS, vec![tom, (2, vec![0.0, 1.0])]);
        assert_eq!(two.who(&turned(0.76), 1.0).0, Some(1));
        assert_eq!(two.who(&turned(0.6), 1.0).0, Some(2));
        assert_eq!(two.who(&turned(0.71), 1.0).0, None);
        assert_eq!(two.who(&[-1.0, 0.0], 1.0).0, None);
    }

    #[test]
    fn animals_have_an_album_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.db");
        let mut writer = People::open(&path).unwrap();
        for (name, pet, picture) in [("Anna", false, 1), ("Tom", true, 2)] {
            let id = writer.add(name, pet).unwrap().unwrap();
            writer.add_picture(id, &[picture]).unwrap();
        }
        let reader = People::open_read_only(&path).unwrap();
        let given = [false, true].map(|pets| {
            let mut album = Album::new(pets);
            let look = |jpeg: &[u8]| Ok(Some(vec![f32::from(jpeg[0])]));
            assert!(album.update(&reader, look).unwrap());
            album.named.given
        });
        assert_eq!(given, [[(1, vec![1.0])], [(2, vec![2.0])]]);
    }

    #[test]
    fn a_face_belongs_to_the_most_similar_person() {
        let samples = [
            (1, vec![1.0, 0.0]),
            (1, vec![0.0, 1.0]),
            (2, vec![-1.0, 0.0]),
        ];
        let who =
            |given: &[Sample], face: &[f32]| Named::new(PEOPLE, given.to_vec()).who(face, 1.0);
        assert_eq!(who(&samples, &[0.0, 1.0]), (Some(1), 1.0));
        assert_eq!(who(&samples, &[-0.8, -0.6]).0, Some(2));
        assert_eq!(who(&samples[2..], &[0.6, 0.8]).0, None);
        assert_eq!(who(&[], &[1.0, 0.0]).0, None);
        // Twins are nobody rather than the wrong one.
        let twins = [(1, vec![1.0, 0.0]), (2, vec![0.9998, 0.02])];
        assert_eq!(who(&twins, &[0.99995, 0.01]).0, None);
        // Unless somebody has said who exactly this one is. The last word counts.
        assert_eq!(who(&twins, &[1.0, 0.0]), (Some(1), 1.0));
        let again = [(1, vec![1.0, 0.0]), (2, vec![1.0, 0.0])];
        assert_eq!(who(&again, &[1.0, 0.0]).0, Some(2));
    }

    #[test]
    fn a_person_is_what_their_faces_have_in_common() {
        // The first number is the person, the others are light and blur.
        let anna = [
            (1, vec![0.5, 0.866, 0.0, 0.0]),
            (1, vec![0.5, 0.0, 0.866, 0.0]),
        ];
        let named = Named::new(PEOPLE, anna.to_vec());
        // Hardly similar to any single face, but to what they have in common.
        let face = [0.45, 0.0, 0.0, 0.893];
        assert!(anna.iter().all(|(_, f)| likeness(f, &face) < ALIKE));
        assert_eq!(named.who(&face, 1.0).0, Some(1));
        // A stranger who has nothing but the light of one picture.
        let stranger = [0.0, 0.38, 0.0, 0.925];
        assert!(likeness(&anna[0].1, &stranger) > ALIKE);
        assert_eq!(named.who(&stranger, 1.0).0, None);
        // The same face given twice does not count twice.
        let twice = [&anna[..], &anna[..1], &anna[..1]].concat();
        let average = |n: &Named| n.average[0].1.clone();
        assert_eq!(average(&Named::new(PEOPLE, twice)), average(&named));
        // Numbers of another model, and faces that cancel each other out.
        let odd = [(1, vec![1.0]), (2, vec![1.0, 0.0]), (2, vec![-1.0, 0.0])];
        assert_eq!(
            Named::new(PEOPLE, odd.to_vec()).who(&[0.0, 1.0], 1.0).0,
            None
        );
    }

    #[test]
    fn a_poor_face_gets_a_name_only_from_people() {
        let named = Named::new(PEOPLE, vec![(1, vec![1.0, 0.0])]);
        assert_eq!(named.who(&[0.8, 0.6], 0.6).0, Some(1));
        assert_eq!(named.who(&[0.8, 0.6], 0.4).0, None);
        assert_eq!(named.who(&[1.0, 0.0], 0.4), (Some(1), 1.0));
    }

    fn seen(text: &str, sure: f32) -> PlateSeen {
        PlateSeen {
            time_ms: 1,
            jpeg: vec![],
            text: text.into(),
            sure,
            votes: sure,
        }
    }

    #[test]
    fn readings_of_a_plate_are_put_together() {
        let result = |list: &[(&str, f32)]| {
            let mut votes = Votes::default();
            list.iter().for_each(|(t, s)| votes.add(seen(t, *s)));
            (votes.settled(), votes.result().map(|p| p.text))
        };
        let some = |t: &str| Some(t.to_owned());
        assert_eq!(result(&[("1AB2345", 0.7)]), (false, None));
        assert_eq!(result(&[("1AB2345", 0.95)]), (false, some("1AB2345")));
        // The same with a letter that looks like a digit, and one wrong reading.
        let three = [("1ABO345", 0.7), ("1AB8345", 0.94), ("1AB0345", 0.8)];
        assert_eq!(result(&three), (false, some("1AB0345")));
        assert!(result(&[("1AB2345", 0.9), ("1AB2345", 0.9)]).0);
    }

    fn scene() -> Scene {
        Scene {
            photo: Photo::new(100, 80, vec![90; 24_000]).unwrap(),
            object: [0.0, 0.0, 100.0, 80.0],
            others: vec![],
        }
    }

    #[test]
    fn looking_stops_when_everything_is_clear() {
        let moments: Vec<_> = (0..5).map(|i| (i * 1000, Area::default())).collect();
        let mut pictures = 0;
        let read = |_: &Scene| {
            Ok(Some(Plate {
                text: "1AB2345".into(),
                sure: 0.9,
                area: [10.0, 10.0, 40.0, 12.0],
            }))
        };
        let count = |pictures: &mut i32, ms: i64| {
            *pictures += 1;
            // Of the first moment there is no recording.
            (ms > 0).then(scene)
        };
        let ask = Ask {
            picture: |ms, _: &Area| Ok(count(&mut pictures, ms)),
            plate: read,
            face: |_: &Scene| Ok(None),
        };
        let (first, problem) = examine(&moments, &[], &nobody(), Look::default(), ask);
        assert!(problem.is_none());
        assert_eq!((pictures, &first.face), (3, &None));
        assert_eq!(first.moments, [1000, 2000]);
        assert_eq!(first.plate.unwrap().text, "1AB2345");

        // The second look adds to the first one.
        pictures = 0;
        let old = Look {
            moments: vec![500],
            plate: Some(seen("1AB2345", 0.95)),
            ..Look::default()
        };
        let ask = Ask {
            picture: |ms, _: &Area| Ok(count(&mut pictures, ms)),
            plate: read,
            face: |_: &Scene| Ok(None),
        };
        let (second, _) = examine(&moments[1..], &[], &nobody(), old, ask);
        assert_eq!((pictures, second.moments), (1, vec![500, 1000]));
        // Everything that was read counts, also the next time.
        assert!((second.plate.unwrap().votes - 1.85).abs() < 1e-6);
    }

    #[test]
    fn a_moment_that_cannot_be_read_does_not_spoil_the_others() {
        let moments: Vec<_> = (0..4).map(|i| (i * 1000, Area::default())).collect();
        let look = |sure: f32| {
            let ask = Ask {
                picture: |ms, _: &Area| match ms {
                    0 => anyhow::bail!("the file is damaged"),
                    _ => Ok(Some(scene())),
                },
                plate: |_: &Scene| {
                    Ok(Some(Plate {
                        text: "1AB2345".into(),
                        sure,
                        area: [10.0, 10.0, 40.0, 12.0],
                    }))
                },
                face: |_: &Scene| Ok(None),
            };
            examine(&moments, &[], &nobody(), Look::default(), ask)
        };
        let (found, problem) = look(0.9);
        assert!(problem.is_some());
        assert_eq!(found.moments, [1000, 2000]);
        assert!(found.plate.is_some());
        // Readings that prove nothing yet are not kept, so they may be read again.
        let (found, _) = look(0.2);
        assert_eq!((found.moments, found.plate), (vec![], None));
    }

    #[test]
    fn an_object_found_twice_is_no_other_one() {
        let area = |x: f32, w: f32| Area {
            x,
            y: 0.2,
            w,
            h: 0.4,
        };
        assert!(shared(&area(0.2, 0.3), &area(0.21, 0.3)) > SAME);
        assert!(shared(&area(0.2, 0.3), &area(0.35, 0.3)) < SAME);
        assert!(shared(&area(0.2, 0.3), &area(0.6, 0.3)).abs() < 1e-6);
    }

    fn face(vector: [f32; 3], quality: f32) -> FaceSeen {
        FaceSeen {
            time_ms: 0,
            jpeg: vec![],
            vector: vector.to_vec(),
            quality,
            person: None,
            likeness: 0.0,
        }
    }

    #[test]
    fn the_faces_of_an_event_are_put_together() {
        let mix = |list: &[FaceSeen]| {
            let mut mix = Mix::default();
            list.iter().for_each(|f| mix.add(f.clone()));
            mix.best.unwrap()
        };
        let named = Named::new(PEOPLE, vec![(1, vec![1.0, 0.0, 0.0])]);
        let who = |f: &FaceSeen| named.who(&f.vector, f.quality).0;
        // From the left and from the right. Alone neither is similar enough.
        let sides = [face([0.2, 0.98, 0.0], 0.8), face([0.2, -0.98, 0.0], 0.8)];
        assert!(sides.iter().all(|f| who(f).is_none()));
        assert_eq!(who(&mix(&sides)), Some(1));

        // People see the clearest one.
        let both = mix(&[sides[0].clone(), face([1.0, 0.0, 0.0], 0.9)]);
        assert!((both.quality - 0.9).abs() < 1e-6);
        assert!((likeness(&both.vector, &both.vector) - 1.0).abs() < 1e-5);
        // What is hardly a face changes nothing, whichever comes first.
        let poor = face([0.0, 0.0, 1.0], 0.1);
        assert_eq!(mix(&[sides[0].clone(), poor.clone()]), sides[0]);
        assert_eq!(mix(&[poor.clone(), sides[0].clone()]), sides[0]);
        assert_eq!(mix(&[face([0.0, 1.0, 0.0], 0.05), poor.clone()]), poor);
    }

    #[test]
    fn what_all_faces_share_gives_nobody_a_name() {
        // Three strangers for the model: the same but for one number each.
        let shared: Vec<f32> = own_traits(&[0.0; 128]).iter().map(|v| -0.31 * v).collect();
        let stranger = |place: usize| {
            let mut face = shared.clone();
            face[place] += 0.35;
            assert!(to_length_1(&mut face));
            face
        };
        assert!(likeness(&stranger(1), &stranger(2)) > ALIKE);
        let named = Named::new(PEOPLE, vec![(1, stranger(1))]);
        assert_eq!(named.who(&stranger(2), 1.0).0, None);
        let mut anna = stranger(1);
        anna[7] += 0.3;
        assert!(to_length_1(&mut anna));
        assert_eq!(named.who(&anna, 1.0).0, Some(1));
    }

    #[test]
    fn a_face_without_a_name_is_looked_at_more_often() {
        let at = |ms: i64| (ms, Area::default());
        let looks = |before: Option<FaceSeen>| {
            let before = Look {
                face: before,
                ..Look::default()
            };
            let ask = Ask {
                picture: |_, _: &Area| Ok(Some(scene())),
                plate: |_: &Scene| Ok(None),
                face: |_: &Scene| Ok(None),
            };
            let more = [at(2000), at(3000)];
            let (look, problem) = examine(&[at(1000)], &more, &nobody(), before, ask);
            assert!(problem.is_none());
            look.moments
        };
        let nameless = face([1.0, 0.0, 0.0], 0.8);
        assert_eq!(looks(Some(nameless.clone())), [1000, 2000, 3000]);
        // It has a name, though not a certain one.
        let named = FaceSeen {
            person: Some(1),
            likeness: 0.3,
            ..nameless
        };
        assert_eq!(looks(Some(named)), [1000]);
        // Nobody showed a face, or hardly one.
        assert_eq!(looks(None), [1000]);
        assert_eq!(looks(Some(face([1.0, 0.0, 0.0], 0.1))), [1000]);
    }

    #[test]
    fn further_looks_need_a_more_similar_face() {
        let named = Named::new(PEOPLE, vec![(1, vec![1.0, 0.0, 0.0])]);
        // At first from one side, which is not similar enough. Then something else.
        let first = face([0.2, 0.98, 0.0], 0.8);
        let run = |then: [f32; 3]| {
            let looks = std::cell::Cell::new(0);
            let ask = Ask {
                picture: |_, _: &Area| Ok(Some(scene())),
                plate: |_: &Scene| Ok(None),
                face: |_: &Scene| {
                    looks.set(looks.get() + 1);
                    Ok(Some(match looks.get() {
                        1 => first.clone(),
                        _ => face(then, 0.8),
                    }))
                },
            };
            let at = |ms: i64| (ms, Area::default());
            let more = [at(2000), at(3000)];
            let (look, _) = examine(&[at(1000)], &more, &named, Look::default(), ask);
            (look.face.unwrap(), look.moments.len())
        };
        // From the other side: together they are Anna, and one look is enough.
        let (anna, looks) = run([0.2, -0.98, 0.0]);
        assert_eq!((anna.person, looks), (Some(1), 2));
        // Together similar enough for a first look, not for a further one.
        let (stranger, looks) = run([0.29, 0.957, 0.0]);
        assert_eq!((stranger.person, looks), (None, 3));
        let together = {
            let mut mix = Mix::default();
            mix.add(first.clone());
            (0..2).for_each(|_| mix.add(face([0.29, 0.957, 0.0], 0.8)));
            mix.best.unwrap()
        };
        let (_, alike) = named.who(&together.vector, 0.8);
        assert!((ALIKE..ALIKE_LATER).contains(&alike), "{alike}");
        // Comparing it again gives no name either.
        assert_eq!(named.who(&stranger.vector, stranger.quality).0, None);
        assert_eq!(stranger.vector, first.vector);
        assert_eq!(stranger.time_ms, 1000);
    }

    #[test]
    fn a_name_given_by_people_is_final() {
        let known = FaceSeen {
            person: Some(1),
            likeness: 1.0,
            ..face([0.0, 1.0, 0.0], 0.4)
        };
        let before = Look {
            face: Some(known.clone()),
            ..Look::default()
        };
        let ask = Ask {
            picture: |_, _: &Area| -> Result<_> { panic!("nothing more to see") },
            plate: |_: &Scene| Ok(None),
            face: |_: &Scene| Ok(None),
        };
        let moments = [(1000, Area::default())];
        let (look, problem) = examine(&moments, &[], &nobody(), before, ask);
        assert!(problem.is_none());
        assert_eq!(look.face, Some(known));
    }

    #[test]
    fn pictures_of_people_are_looked_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.db");
        let mut writer = People::open(&path).unwrap();
        let anna = writer.add("Anna", false).unwrap().unwrap();
        writer.add_picture(anna, &[1]).unwrap();
        let bad = writer.add_picture(anna, &[0]).unwrap().unwrap();
        let reader = People::open_read_only(&path).unwrap();
        let (mut album, looks) = (Album::new(false), std::cell::Cell::new(0));
        let look = |jpeg: &[u8]| {
            looks.set(looks.get() + 1);
            Ok((jpeg[0] > 0).then(|| vec![f32::from(jpeg[0])]))
        };
        assert!(album.update(&reader, look).unwrap());
        assert!(!album.update(&reader, look).unwrap());
        assert_eq!(album.named.given, [(anna, vec![1.0])]);
        assert_eq!(album.faceless(), [bad]);
        writer.add_picture(anna, &[3]).unwrap();
        assert!(album.update(&reader, look).unwrap());
        assert_eq!((album.named.given.len(), looks.get()), (2, 3));
        writer.refuse(7, 100).unwrap();
        assert!(album.update(&reader, look).unwrap());
        assert!(album.refused.contains(&(7, 100)));
        writer.remove(anna).unwrap();
        assert!(album.update(&reader, look).unwrap());
        assert!(album.named.given.is_empty() && album.faceless().is_empty());
    }
}
