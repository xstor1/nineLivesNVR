//! Descriptions of events by a language model in a server of its own.
//!
//! The server speaks the protocol of OpenAI, which llama.cpp, Ollama, vLLM and
//! others understand. None of it may disturb the detection: without the server
//! events only have no descriptions, and they get them when it is back.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use config::Object;
use events::{Description, Event, Events, Sights};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::learn::same_file;
use crate::queue::lock;
use crate::sharp::Recording;
use crate::state::State;
use crate::thumbnail::close;
use crate::track;

const INSTRUCTIONS: &str = include_str!("describe.txt");
/// More pictures cost time and tell little new.
const MOST_OBJECT: usize = 3;
const IDLE: Duration = Duration::from_secs(1);
/// The first answer after a start takes half a minute.
const TIMEOUT: Duration = Duration::from_secs(120);
/// A server that is switched off does not even refuse.
const CONNECT: Duration = Duration::from_secs(10);
const LONGEST_REST: Duration = Duration::from_secs(5);
/// The first wait for a server that does not answer. Each further is twice as
/// long, up to a minute.
const PATIENCE: Duration = Duration::from_secs(2);
const LONGEST_PATIENCE: Duration = Duration::from_secs(60);
/// So often an event may bring the server down before it is given up.
const MOST_TRIES: u32 = 3;
/// Events of which tries are counted.
const MOST_COUNTED: usize = 1000;
/// After so many refused in a row something is wrong with the server.
const MOST_REFUSED: u32 = 5;
const LONGEST_ANSWER: u64 = 1 << 20;
const LONGEST_TEXT: usize = 400;

#[derive(Debug)]
enum Trouble {
    /// Nobody answers. The event waits.
    Away(anyhow::Error),
    /// The server took the question, but no answer came in time or it failed.
    Broke(anyhow::Error),
    /// It will not be better the next time.
    Useless(anyhow::Error),
}

pub struct Describer {
    pub path: PathBuf,
    pub state: Arc<State>,
    pub stop: Arc<AtomicBool>,
    pub settings: config::Describe,
    pub recording: Option<Arc<Recording>>,
    /// Number of the event that is being described, or 0. If that ends in a crash,
    /// it is not tried again.
    pub doing: AtomicI64,
}

/// Whatever else it may be. Without these the model would have to call a coat
/// one of the objects.
const OTHER_ANIMAL: &str = "other animal";
const OTHER_VEHICLE: &str = "other vehicle";
const OTHERS: [&str; 4] = [OTHER_ANIMAL, OTHER_VEHICLE, "thing", "nothing recognisable"];

/// Pictures from the recording if there are any. Otherwise the best one of the
/// substream first, then some of the others from the whole time.
fn chosen<'a>(
    sights: &'a Sights,
    sharp: Option<&'a [Vec<u8>; 2]>,
) -> Vec<(&'static str, &'a [u8])> {
    if let Some([object, around]) = sharp {
        return vec![
            ("The object:", object),
            ("The same with what is around it:", around),
        ];
    }
    let mut pictures: Vec<(_, &[u8])> = Vec::new();
    if let Some(best) = &sights.best {
        pictures.push(("The object:", best.as_slice()));
    }
    let others = &sights.object;
    let wanted = (MOST_OBJECT - pictures.len()).min(others.len());
    for i in 0..wanted {
        // The last one of each part, so the end of the event is always there.
        let place = (i + 1) * others.len() / wanted - 1;
        let name = if pictures.is_empty() {
            "The object:"
        } else {
            "The object at another time:"
        };
        pictures.push((name, &others[place]));
    }
    if let Some(scene) = sights.scene.first() {
        pictures.push(("The whole view:", scene));
    }
    pictures
}

/// What the detector says is not told: small models agree with everything.
fn question(model: Option<&str>, pictures: &[(&str, &[u8])]) -> Value {
    let mut content = Vec::new();
    for (name, jpeg) in pictures {
        content.push(json!({ "type": "text", "text": name }));
        let url = format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg));
        content.push(json!({ "type": "image_url", "image_url": { "url": url } }));
    }
    let kinds: Vec<_> = Object::ALL.iter().map(|o| o.name()).chain(OTHERS).collect();
    // The form only cuts off what does not fit. A model that does not know what it may
    // say calls a dog a person.
    let instructions = format!(
        "{} One of: \"{}\".",
        INSTRUCTIONS.trim_end(),
        kinds.join("\", \"")
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "description": { "type": "string", "maxLength": 300 },
            "kind": { "type": "string", "enum": kinds },
        },
        "required": ["description", "kind"],
        "additionalProperties": false,
    });
    let mut question = json!({
        "messages": [
            { "role": "system", "content": instructions },
            { "role": "user", "content": content },
        ],
        "temperature": 0,
        "max_tokens": 200,
        "response_format": {
            "type": "json_schema",
            "json_schema": { "name": "event", "strict": true, "schema": schema },
        },
        "chat_template_kwargs": { "enable_thinking": false },
    });
    if let Some(model) = model {
        question["model"] = model.into();
    }
    question
}

fn words(object: Object) -> &'static [&'static str] {
    match object {
        Object::Person => &[
            "person", "man", "woman", "child", "people", "men", "women", "children",
        ],
        Object::Car => &["car", "suv", "sedan", "van", "hatchback", "cars", "vans"],
        Object::Bicycle => &["bicycle", "bicycles", "bike", "bikes"],
        Object::Motorcycle => &["motorcycle", "motorcycles", "scooter"],
        Object::Dog => &["dog", "dogs", "puppy"],
        Object::Cat => &["cat", "cats", "kitten", "kittens"],
        Object::Truck => &[
            "truck", "trucks", "lorry", "lorries", "pickup", "van", "vans",
        ],
        Object::Bus => &["bus", "buses", "minibus", "coach"],
        Object::Bird => &[
            "bird",
            "birds",
            "pigeon",
            "crow",
            "magpie",
            "blackbird",
            "sparrow",
            "duck",
            "goose",
            "swan",
            "heron",
            "stork",
            "owl",
            "hawk",
            "gull",
            "seagull",
            "hen",
            "chicken",
            "chickens",
            "rooster",
        ],
        Object::Horse => &["horse", "horses", "pony", "foal"],
        Object::Cow => &["cow", "cows", "cattle", "calf", "bull"],
        Object::Sheep => &["sheep", "lamb", "lambs"],
        Object::Bear => &["bear", "bears"],
    }
}

/// Further words for the same. They only confirm what was detected, and never make
/// something else of it. No such list is complete, so a word that is missing here
/// is not enough for doubt: the kind the model chose has to differ as well.
fn more_words(object: Object) -> &'static [&'static str] {
    match object {
        Object::Person => &[
            "persons",
            "somebody",
            "someone",
            "human",
            "humans",
            "adult",
            "adults",
            "boy",
            "boys",
            "girl",
            "girls",
            "kid",
            "kids",
            "baby",
            "toddler",
            "teenager",
            "teenagers",
            "guy",
            "lady",
            "ladies",
            "gentleman",
            "individual",
            "individuals",
            "couple",
            "crowd",
            "pedestrian",
            "pedestrians",
            "cyclist",
            "cyclists",
            "motorcyclist",
            "biker",
            "rider",
            "riders",
            "driver",
            "passenger",
            "worker",
            "workers",
            "courier",
            "postman",
            "mailman",
            "jogger",
            "runner",
            "policeman",
            "officer",
            "firefighter",
        ],
        Object::Car => &[
            "suvs",
            "sedans",
            "minivan",
            "wagon",
            "estate",
            "coupe",
            "convertible",
            "jeep",
            "crossover",
            "limousine",
            "taxi",
            "cab",
            "automobile",
            "hatchbacks",
        ],
        Object::Bicycle => &["cyclist", "cyclists", "ebike", "tricycle"],
        Object::Motorcycle => &[
            "motorbike",
            "motorbikes",
            "moped",
            "mopeds",
            "scooters",
            "bike",
            "bikes",
            "motorcyclist",
            "biker",
        ],
        Object::Dog => &[
            "puppies",
            "pup",
            "hound",
            "canine",
            "labrador",
            "retriever",
            "shepherd",
            "terrier",
            "poodle",
            "dachshund",
            "husky",
            "bulldog",
            "beagle",
            "collie",
            "spaniel",
            "chihuahua",
            "rottweiler",
        ],
        Object::Cat => &["feline", "kitty", "tabby", "tomcat"],
        Object::Truck => &["pickups", "tractor", "trailer"],
        Object::Bus => &["coaches", "minibuses"],
        Object::Bird => &[
            "pigeons",
            "crows",
            "magpies",
            "blackbirds",
            "sparrows",
            "ducks",
            "geese",
            "swans",
            "herons",
            "storks",
            "owls",
            "hawks",
            "gulls",
            "seagulls",
            "hens",
            "dove",
            "doves",
            "raven",
            "robin",
            "starling",
            "starlings",
            "thrush",
            "woodpecker",
            "jay",
            "parrot",
            "turkey",
            "pheasant",
            "peacock",
            "finch",
            "swallow",
            "buzzard",
            "falcon",
            "eagle",
            "kestrel",
        ],
        Object::Horse => &["ponies", "foals", "mare", "stallion"],
        Object::Cow => &["calves", "bulls", "ox", "oxen", "heifer"],
        Object::Sheep => &["ewe", "ewes", "ram", "rams"],
        Object::Bear => &["cub", "cubs"],
    }
}

/// Whether this is a word for the object, however rare.
fn is_word_for(object: Object, word: &str) -> bool {
    words(object).contains(&word) || more_words(object).contains(&word)
}

/// The same, but a car may be called a truck, a bus or just a vehicle. The detector
/// confuses them, and none of it is doubt that something is there.
fn fits(object: Object, word: &str) -> bool {
    const LARGE: [Object; 3] = [Object::Car, Object::Truck, Object::Bus];
    const ANY: [&str; 5] = ["vehicle", "vehicles", "ambulance", "camper", "motorhome"];
    is_word_for(object, word)
        || LARGE.contains(&object)
            && (ANY.contains(&word) || LARGE.iter().any(|o| is_word_for(*o, word)))
}

fn said(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Small models sometimes describe the object and call it something else. The
/// text is right then: it was made first, from what the model saw.
fn names(text: &str, object: Object) -> bool {
    names_any(text, words(object))
}

/// "No dog can be seen" and "a statue of a man" name it as well.
const OTHER: [&str; 12] = [
    "no",
    "not",
    "none",
    "nobody",
    "without",
    "shadow",
    "reflection",
    "statue",
    "poster",
    "mannequin",
    "teddy",
    "stuffed",
];
const ARTICLES: [&str; 3] = ["a", "an", "the"];
/// What comes after these is something else.
const BETWEEN: [&str; 13] = [
    "of", "with", "near", "next", "on", "in", "at", "behind", "beside", "by", "like", "under",
    "above",
];
/// "A cat tree" is furniture.
const THINGS: [&str; 14] = [
    "tree", "tower", "bed", "house", "toy", "litter", "food", "door", "flap", "bowl", "seat",
    "carrier", "cage", "figurine",
];

/// Said of people, and of animals as well: "an adult cat".
const OF_ANIMALS: [&str; 2] = ["adult", "baby"];

/// Whether the text is about this, by what comes first in it. More kinds of sentences
/// count than in `names`, because nothing but doubt depends on it.
fn is_about(text: &str, word_fits: impl Fn(&str) -> bool) -> bool {
    /// Not the object, but something made to look like it.
    const MADE: [&str; 7] = [
        "scarecrow",
        "sculpture",
        "doll",
        "drawing",
        "painting",
        "picture",
        "photo",
    ];
    /// Here the first thing ends and what it does begins.
    const DOES: [&str; 12] = [
        "is", "are", "was", "were", "has", "have", "can", "cannot", "looks", "appears", "that",
        "which",
    ];
    const MANY: [&str; 9] = [
        "group", "herd", "flock", "pack", "pair", "couple", "crowd", "row", "line",
    ];
    /// "A man's face" is the man, "a man's coat" is not.
    const BODY: [&str; 10] = [
        "face", "head", "body", "back", "arm", "arms", "hand", "hands", "leg", "legs",
    ];
    const PARTS: [&str; 4] = ["headlight", "headlights", "light", "lights"];
    /// "A human-like mannequin", "a dog-shaped bush".
    const RESEMBLES: [&str; 3] = ["like", "shaped", "sized"];
    const LONGEST: usize = 14;

    let said = said(text);
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    let start = match said.as_slice() {
        ["there" | "it" | "this" | "these" | "here", "is" | "are", ..] => 2,
        ["the", "image" | "picture" | "photo" | "view", "shows", ..] => 3,
        _ => 0,
    };
    let at = |place: usize| said.get(place).copied().unwrap_or_default();
    let unreal = |w: &str| OTHER.contains(&w) || MADE.contains(&w);
    for place in start..said.len().min(start + LONGEST) {
        let word = at(place);
        let before = if place > start { at(place - 1) } else { "" };
        if unreal(word) {
            return false;
        }
        let next = at(place + 1);
        // "A couple of cats" is about cats, "a couple" is about people.
        let counts = MANY.contains(&word) && next == "of";
        let after = said.get(place + 1..).unwrap_or_default();
        let describes = OF_ANIMALS.contains(&word) && {
            let ends = |w: &str| ARTICLES.contains(&w) || BETWEEN.contains(&w) || DOES.contains(&w);
            let mut same = after.iter().take(3).take_while(|w| !ends(w));
            same.any(|w| is_animal(w))
        };
        if word_fits(word) && !counts && !describes {
            // "A dog statue", but not "a man without a hat".
            let image = unreal(next) && !["no", "not", "without"].contains(&next);
            let owns = next == "s" && !BODY.contains(&at(place + 2));
            let other = [&THINGS[..], &PARTS, &RESEMBLES];
            if !owns && !image && !other.iter().any(|o| o.contains(&next)) {
                return !is_absent(after) && !is_shown_on(after, unreal);
            }
        }
        // "A man and a dog" are both there.
        let goes_on = place == start || before == "and";
        if ARTICLES.contains(&word) && !goes_on
            || BETWEEN.contains(&word) && !(word == "of" && MANY.contains(&before))
            || DOES.contains(&word)
        {
            return false;
        }
    }
    false
}

/// "A person ... cannot be seen", "... is not in the image", by what follows the person.
fn is_absent(after: &[&str]) -> bool {
    const SEEN: [&str; 6] = ["seen", "visible", "present", "shown", "detected", "found"];
    let after = match after {
        ["who" | "that" | "which", rest @ ..] => rest,
        _ => after,
    };
    let rest = match after {
        ["cannot", rest @ ..] | [_, "no", "longer", rest @ ..] => rest,
        [
            "is" | "are" | "was" | "were" | "can" | "could" | "does" | "do" | "isn" | "aren"
            | "wasn" | "weren" | "couldn" | "doesn" | "don",
            "not" | "t",
            rest @ ..,
        ] => rest,
        _ => return false,
    };
    // "A man is not wearing a hat in the picture" is there.
    rest.iter().take(3).any(|w| SEEN.contains(w))
        || matches!(
            rest,
            ["there" | "here", ..]
                | [
                    "in",
                    "the" | "this",
                    "image" | "picture" | "photo" | "view" | "scene" | "frame",
                    ..
                ]
        )
}

/// "A man ... on a poster", "... is shown in a painting".
fn is_shown_on(after: &[&str], unreal: impl Fn(&str) -> bool) -> bool {
    let place = after.iter().take(3).position(|w| ["on", "in"].contains(w));
    match place.map(|p| &after[p + 1..]) {
        // "The man in the picture" is what the camera sees.
        Some(["a" | "an", what, ..]) => unreal(what),
        Some(["the", what, ..]) => *what == "poster",
        _ => false,
    }
}

fn is_animal(word: &str) -> bool {
    let animals = Object::ALL.into_iter();
    let mut animals = animals.filter(|o| track::kind(*o) == track::kind(Object::Cat));
    animals.any(|o| is_word_for(o, word))
}

/// "A woman is walking her dog": the dog comes second and is there all the same.
/// "A bin is blocking cars" does not say that.
fn is_with_somebody(text: &str, word_fits: impl Fn(&str) -> bool) -> bool {
    const ACTS: [&str; 16] = [
        "walking", "walks", "riding", "rides", "holding", "holds", "carrying", "carries",
        "leading", "leads", "feeding", "feeds", "petting", "pets", "driving", "drives",
    ];
    let said = said(text);
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    let Some(act) = said.iter().take(10).position(|w| ACTS.contains(w)) else {
        return false;
    };
    if said[..act].iter().any(|w| OTHER.contains(w)) {
        return false;
    }
    let after = &said[act + 1..];
    let what = after.iter().take(5);
    let mut what = what.take_while(|w| !BETWEEN.contains(w) && !OTHER.contains(w) && **w != "toy");
    let place = what.position(|w| word_fits(w));
    place.is_some_and(|p| {
        let next = after.get(p + 1).copied().unwrap_or_default();
        next != "s" && !THINGS.contains(&next) && !OTHER.contains(&next)
    })
}

fn names_any(text: &str, words: &[&str]) -> bool {
    let said = said(text);
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    let thing = |place: usize| said.get(place + 1).is_some_and(|w| THINGS.contains(w));
    let subject = said.iter().enumerate().skip(1).take(6);
    said.first()
        .is_some_and(|w| ["a", "an", "the", "two", "three"].contains(w))
        && !said.iter().any(|w| OTHER.contains(w))
        && subject
            // Another article begins another thing.
            .take_while(|(_, w)| !BETWEEN.contains(w) && !ARTICLES.contains(w))
            .any(|(place, w)| words.contains(w) && !thing(place))
}

/// What the model really sees in place of a wrong detection. Both its words and
/// the kind have to say so. Otherwise the event only counts as doubtful.
fn instead(kind: &str, text: &str, object: Object) -> Option<Object> {
    let seen = Object::from_name(kind).filter(|k| *k != object)?;
    let animal = track::kind(seen) == track::kind(Object::Cat) && names_any(text, &["animal"]);
    // "Bike" can be a motorcycle, but not if the model chose the bicycle.
    let word = |w: &str| {
        words(object).contains(&w) || more_words(object).contains(&w) && !words(seen).contains(&w)
    };
    let right = names(text, object) || is_about(text, word) || is_with_somebody(text, word);
    (!right && (names(text, seen) || animal)).then_some(seen)
}

/// "Two cats are on the floor", but the kind is a person: one of them is wrong.
fn contradicts(text: &str, object: Object) -> bool {
    let others = Object::ALL.into_iter().filter(|o| *o != object);
    let mut others = others.filter(|o| names(text, *o));
    let fits = |w: &String| fits(object, w) && !OF_ANIMALS.contains(&w.as_str());
    others.next().is_some() && !said(text).iter().any(fits)
}

fn agrees(kind: &str, object: Object) -> bool {
    let vehicle = track::kind(object) == track::kind(Object::Car);
    kind == object.name() || vehicle && kind == OTHER_VEHICLE
}

/// The description and what the object is, if it is not what was detected.
fn understand(answer: &str, object: Object) -> Result<(Description, Option<Object>)> {
    #[derive(Deserialize)]
    struct Said {
        description: String,
        kind: String,
    }
    let answer: Value = serde_json::from_str(answer).context("the answer is not JSON")?;
    let said = answer["choices"][0]["message"]["content"]
        .as_str()
        .context("the answer has no text")?;
    let said: Said = serde_json::from_str(said).context("the model did not keep to the form")?;
    // It comes from outside, even though it is only a text.
    let words = said
        .description
        .split(|c: char| c.is_whitespace() || c.is_control());
    let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
    let text: String = words.join(" ").chars().take(LONGEST_TEXT).collect();
    ensure!(!text.is_empty(), "the description is empty");
    let instead = instead(&said.kind, &text, object);
    let confirmed = instead.is_some()
        || is_about(&text, |w| fits(object, w))
        || is_with_somebody(&text, |w| fits(object, w))
        || agrees(&said.kind, object) && !contradicts(&text, object);
    Ok((Description { text, confirmed }, instead))
}

impl Describer {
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

    /// Runs until the end of the process, which does not wait for it: an answer
    /// may take long, and an event without one is asked about again.
    pub fn run(&self) -> Result<()> {
        lock(&self.state.analyzer).describe.wanted = true;
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .timeout_connect(Some(CONNECT))
            .http_status_as_error(false)
            // Pictures go to the configured address and nowhere else.
            .proxy(None)
            .max_redirects(0)
            .build()
            .new_agent();
        while !self.stopping() {
            // Problems with the database are temporary or are solved by the store.
            if let Err(e) = self.work(
                |event| self.sharp(event),
                |question| self.ask(&agent, question),
            ) {
                warn!("cannot describe events: {e:#}");
                self.sleep(Duration::from_secs(10));
            }
        }
        Ok(())
    }

    /// Without the recording the pictures of the substream have to do.
    fn sharp(&self, event: &Event) -> Option<[Vec<u8>; 2]> {
        let recording = self.recording.as_ref()?;
        let picture = recording.picture(&event.camera, event.best_ms);
        let cut = picture.and_then(|raw| raw.map(|raw| close(&raw, &event.area)).transpose());
        cut.unwrap_or_else(|e| {
            warn!(camera = %event.camera, "no sharp picture of event {}: {e:#}", event.id);
            None
        })
    }

    fn ask(&self, agent: &ureq::Agent, question: &Value) -> Result<String, Trouble> {
        let url = format!("{}/v1/chat/completions", self.settings.server);
        let sent = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .send(question.to_string());
        let mut answer = sent.map_err(|e| {
            use ureq::{Error, Timeout};
            let away = match &e {
                Error::HostNotFound | Error::ConnectionFailed => true,
                Error::Timeout(Timeout::Connect | Timeout::Resolve) => true,
                Error::Io(e) => matches!(
                    e.kind(),
                    ErrorKind::ConnectionRefused
                        | ErrorKind::HostUnreachable
                        | ErrorKind::NetworkUnreachable
                        | ErrorKind::NetworkDown
                ),
                _ => false,
            };
            // A server that dies over a question closes the connection.
            if away {
                Trouble::Away(e.into())
            } else {
                Trouble::Broke(e.into())
            }
        })?;
        let status = answer.status();
        let body = answer.body_mut().with_config().limit(LONGEST_ANSWER);
        let body = body
            .read_to_string()
            .map_err(|e| Trouble::Broke(e.into()))?;
        match status.as_u16() {
            200 => Ok(body),
            // The model is being loaded or too many ask.
            429 | 503 => Err(Trouble::Away(anyhow!("the server is busy ({status})"))),
            // A wrong address, key or name of the model. No fault of the event.
            401 | 403 | 404 | 405 => Err(Trouble::Away(anyhow!(
                "the server does not accept questions ({status}), check [describe]"
            ))),
            500.. => Err(Trouble::Broke(anyhow!("the server failed ({status})"))),
            _ => Err(Trouble::Useless(anyhow!(
                "the server refused it ({status})"
            ))),
        }
    }

    /// Returns when the database was replaced or the process ends.
    fn work(
        &self,
        sharp: impl Fn(&Event) -> Option<[Vec<u8>; 2]>,
        ask: impl Fn(&Value) -> Result<String, Trouble>,
    ) -> Result<()> {
        let same = same_file(&self.path)?;
        let mut events = Events::open(&self.path)?;
        let crashed = self.doing.swap(0, Ordering::Relaxed);
        if crashed != 0 {
            events.described(crashed, None, None)?;
            lock(&self.state.analyzer).describe.failed += 1;
        }
        let mut patience = PATIENCE;
        let mut tries: HashMap<i64, u32> = HashMap::new();
        let mut refused = 0;
        // Cutting it out needs the decoder of the card, and nobody may answer for hours.
        let mut picture = None;
        while !self.stopping() && same()? {
            let next = events.undescribed()?;
            lock(&self.state.analyzer).describe.waiting = events.undescribed_count()?;
            let Some((event, sights)) = next else {
                self.sleep(IDLE);
                continue;
            };
            self.doing.store(event.id, Ordering::Relaxed);
            let (_, cut) = match picture.take() {
                Some((id, cut)) if id == event.id => picture.insert((id, cut)),
                _ => picture.insert((event.id, sharp(&event))),
            };
            let pictures = chosen(&sights, cut.as_ref());
            let question = question(self.settings.model.as_deref(), &pictures);
            let started = Instant::now();
            let answer = ask(&question)
                .and_then(|answer| understand(&answer, event.object).map_err(Trouble::Useless));
            let took = started.elapsed();
            self.doing.store(0, Ordering::Relaxed);
            if self.stopping() {
                break;
            }
            if tries.len() > MOST_COUNTED {
                tries.clear();
            }
            let tried = tries.get(&event.id).copied().unwrap_or(0) + 1;
            refused = match &answer {
                Err(Trouble::Useless(_)) => refused + 1,
                _ => 0,
            };
            let away = match answer {
                Ok((description, instead)) => {
                    events.described(event.id, Some(&description), instead)?;
                    tries.remove(&event.id);
                    let mut analyzer = lock(&self.state.analyzer);
                    let status = &mut analyzer.describe;
                    status.described += 1;
                    status.doubtful += u64::from(!description.confirmed || instead.is_some());
                    status.seconds += took.as_secs_f64();
                    if status.error.take().is_some() {
                        info!("events are described again");
                    }
                    None
                }
                Err(Trouble::Away(e)) => Some(e),
                Err(Trouble::Broke(e)) if tried < MOST_TRIES => {
                    tries.insert(event.id, tried);
                    Some(e)
                }
                Err(Trouble::Broke(e) | Trouble::Useless(e)) => {
                    events.described(event.id, None, None)?;
                    tries.remove(&event.id);
                    let mut analyzer = lock(&self.state.analyzer);
                    analyzer.describe.failed += 1;
                    if refused >= MOST_REFUSED {
                        analyzer.describe.error = Some(format!("{e:#}"));
                    }
                    drop(analyzer);
                    warn!("event {} stays without a description: {e:#}", event.id);
                    None
                }
            };
            if let Some(e) = away {
                let e = format!("{e:#}");
                let known = lock(&self.state.analyzer).describe.error.replace(e.clone());
                if known.is_none() {
                    warn!("events are not described at the moment: {e}");
                }
                self.sleep(patience);
                patience = (2 * patience).min(LONGEST_PATIENCE);
            } else {
                patience = PATIENCE;
                // The model may use the same card as the detection.
                self.sleep(took.min(LONGEST_REST));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use events::{Area, Change};

    use super::*;

    #[test]
    fn a_cat_taken_for_a_person_becomes_a_cat() {
        let judge = |text, kind, object| {
            let (d, instead) = understand(&said(text, kind), object).unwrap();
            (d.confirmed, instead)
        };
        let person = |text, kind| judge(text, kind, Object::Person);
        let cat = (true, Some(Object::Cat));
        // Things the model said about cats that were detected as people.
        assert_eq!(person("Two cats are sitting on a dark table.", "cat"), cat);
        assert_eq!(
            person("A small, orange and white cat is walking.", "cat"),
            cat
        );
        assert_eq!(person("An orange, furry animal is standing.", "cat"), cat);
        let (doubt, sure) = ((false, None), (true, None));
        assert_eq!(
            person("Two cats are visible on the floor.", "person"),
            doubt
        );
        // Not every mention is the object.
        assert_eq!(person("A wooden cat tree with a round hole.", "cat"), doubt);
        assert_eq!(person("A person is holding a cat.", "cat"), sure);
        assert_eq!(person("A man sits at a desk with a cat.", "person"), sure);
        assert_eq!(person("A cat tree and somebody behind it.", "person"), sure);
        assert_eq!(judge("A grey cat is asleep.", "cat", Object::Cat), sure);
    }

    #[test]
    fn a_vehicle_is_no_doubt_about_a_car() {
        let judge = |text, kind, object| {
            let (d, instead) = understand(&said(text, kind), object).unwrap();
            (d.confirmed, instead)
        };
        let (doubt, sure) = ((false, None), (true, None));
        let text = "A red vehicle with a bright headlight is crossing a zebra crossing.";
        for object in [Object::Car, Object::Truck, Object::Bus] {
            assert_eq!(judge(text, "thing", object), sure, "{object:?}");
        }
        // It says nothing about these.
        assert_eq!(judge(text, "thing", Object::Bicycle), doubt);
        assert_eq!(judge(text, "thing", Object::Person), doubt);
        let shadow = "The shadow of a vehicle is on the road.";
        assert_eq!(judge(shadow, "thing", Object::Car), doubt);
    }

    #[test]
    fn a_missing_word_is_no_doubt() {
        use Object::{Bicycle, Bird, Car, Cat, Cow, Dog, Horse, Motorcycle, Person, Truck};
        let confirmed = |text, kind, object| {
            let (d, instead) = understand(&said(text, kind), object).unwrap();
            d.confirmed && instead.is_none()
        };
        // Other words for the same, although the kind that was chosen does not fit.
        for (text, object) in [
            ("A cyclist rides along the road.", Person),
            ("A cyclist rides along the road.", Bicycle),
            ("A young boy runs.", Person),
            ("A delivery driver carries a box.", Person),
            ("A silver hatchback estate is parked.", Car),
            ("A dark pickup is parked.", Car),
            ("A yellow taxi waits.", Car),
            ("An ambulance drives past.", Truck),
            ("A black motorbike is parked.", Motorcycle),
            ("A brown labrador lies on grass.", Dog),
            ("A striped tabby sits on a wall.", Cat),
            ("Two grey pigeons walk.", Bird),
            ("A white mare stands in a field.", Horse),
            ("A herd of cows.", Cow),
        ] {
            assert!(confirmed(text, "thing", object), "{text} {object:?}");
        }
        // Other ways to say it.
        for (text, object) in [
            ("People are walking on the pavement.", Person),
            ("Someone in a dark jacket walks by.", Person),
            ("Several cars are parked.", Car),
            ("Red car driving on a wet road.", Car),
            ("There is a red car on the road.", Car),
            ("It is a black dog.", Dog),
            ("The image shows a man in a coat.", Person),
            ("A group of people stands at a gate.", Person),
            ("A man and a dog walk.", Dog),
            (
                "A small, orange and white, very long haired cat walks.",
                Cat,
            ),
            ("A silver car is parked, its lights are not on.", Car),
            ("A man without a hat walks.", Person),
            (
                "A white car drives, its reflection is on the wet road.",
                Car,
            ),
        ] {
            assert!(confirmed(text, "thing", object), "{text} {object:?}");
        }
        // Somebody else comes first, but it is there.
        for (text, object) in [
            ("A woman is walking her dog.", Dog),
            ("A man is walking two dogs.", Dog),
            ("A man is walking a dog.", Dog),
            ("A girl is riding a brown horse.", Horse),
            ("A man is not wearing a hat in the picture.", Person),
            ("A man in the picture walks.", Person),
            ("A man's face is not visible.", Person),
            ("A couple walks along the road.", Person),
            ("A couple of people wait.", Person),
        ] {
            assert!(confirmed(text, "thing", object), "{text} {object:?}");
        }
        // The kind is right and the text only names it more exactly.
        assert!(confirmed("A white truck drives past.", "car", Car));
        assert!(confirmed("A bike rider waits.", "person", Person));
        // Somebody on a bicycle was detected, and that is right.
        assert!(confirmed("A bike rider waits.", "bicycle", Person));
    }

    #[test]
    fn real_doubt_stays() {
        use Object::{Bicycle, Bird, Car, Cat, Dog, Motorcycle, Person};
        for (text, object) in [
            ("A dark coat hangs on a hook.", Person),
            ("Something that looks like a person.", Person),
            ("A scarecrow stands in a field.", Person),
            ("A man's coat hangs on a hook.", Person),
            ("A dog statue stands on a step.", Dog),
            ("Dog food is in a bowl.", Dog),
            ("Cat tree next to a window.", Cat),
            ("There is no car on the road.", Car),
            ("There are no people.", Person),
            ("Nobody is there.", Person),
            ("A person cannot be seen.", Person),
            ("A car is not visible.", Car),
            ("A car seat stands on the floor.", Car),
            ("The shadow of a car on a wall.", Car),
            ("A picture of a man.", Person),
            ("A bird house hangs in a tree.", Bird),
            ("A bush moves in front of a car.", Car),
            ("A bin is blocking cars.", Car),
            ("Car headlights light up the road.", Car),
            ("A person is not present.", Person),
            ("A person is not in the image.", Person),
            ("There is a person who is not there.", Person),
            ("A dog is no longer visible.", Dog),
            ("A couple of cats are sitting on a table.", Person),
            ("A crowd of birds sits on a roof.", Person),
            ("A human-like mannequin stands in a shop.", Person),
            ("A dog-shaped bush stands in a garden.", Dog),
            ("A man on a poster hangs on the wall.", Person),
        ] {
            let (d, instead) = understand(&said(text, "thing"), object).unwrap();
            assert_eq!((d.confirmed, instead), (false, None), "{text} {object:?}");
        }
        // What was wrongly detected still gets its right kind.
        let instead = |text, kind, object| understand(&said(text, kind), object).unwrap().1;
        assert_eq!(
            instead("A white truck drives past.", "truck", Car),
            Some(Object::Truck)
        );
        assert_eq!(instead("A black cat sits.", "cat", Dog), Some(Cat));
        // Words that are also said of others do not prevent that.
        assert_eq!(
            instead("An adult cat sits on a chair.", "cat", Person),
            Some(Cat)
        );
        assert_eq!(
            instead("A baby bird sits in a nest.", "bird", Person),
            Some(Bird)
        );
        assert_eq!(
            instead("A blue bike leans on a wall.", "bicycle", Motorcycle),
            Some(Bicycle)
        );
        // Without a better word they are enough.
        assert_eq!(instead("A cyclist waits.", "bicycle", Person), None);
    }

    fn said(description: &str, kind: &str) -> String {
        let content = json!({ "description": description, "kind": kind });
        json!({ "choices": [{ "message": { "content": content.to_string() } }] }).to_string()
    }

    fn event(id: i64) -> [Change; 2] {
        let event = Event {
            id,
            camera: "gate".into(),
            object: Object::Dog,
            start_ms: id,
            last_ms: id,
            end_ms: Some(id),
            score: 0.9,
            best_ms: id,
            area: Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: events::Recognised::default(),
        };
        [Change::Event(event), Change::Sight(id, false, vec![1])]
    }

    #[test]
    fn pictures_from_the_whole_event_are_chosen() {
        let object = |n: u8| (0..n).map(|i| vec![i]).collect();
        let mut sights = Sights {
            best: Some(vec![99]),
            object: object(5),
            scene: vec![vec![77], vec![78]],
        };
        let bytes = |s: &Sights| -> Vec<u8> { chosen(s, None).iter().map(|(_, j)| j[0]).collect() };
        assert_eq!(bytes(&sights), [99, 1, 4, 77]);
        sights.best = None;
        assert_eq!(bytes(&sights), [0, 2, 4, 77]);
        assert_eq!(chosen(&sights, None)[0].0, "The object:");
        sights.object = object(1);
        sights.scene.clear();
        assert_eq!(bytes(&sights), [0]);
        assert_eq!(bytes(&Sights::default()), [0; 0]);
        let sharp = [vec![5], vec![6]];
        let pictures = chosen(&sights, Some(&sharp));
        assert_eq!([pictures[0].1, pictures[1].1], [[5], [6]]);
        let question = question(Some("small"), &chosen(&sights, None)).to_string();
        assert!(question.contains("data:image/jpeg;base64,AA=="));
        assert!(question.contains(r#""enum":["person","car""#));
        let told = |kind: &str| question.contains(&format!(r#"\"{kind}\""#));
        for kind in Object::ALL.iter().map(|o| o.name()).chain(OTHERS) {
            assert!(told(kind), "the model has to know that it may say {kind}");
        }
        assert!(
            !question.contains("detector"),
            "it must not be told what to see"
        );
        assert!(question.contains(r#""model":"small""#));
    }

    #[test]
    fn a_text_about_the_object_confirms_it() {
        let confirmed = |text, object| {
            understand(&said(text, "thing"), object)
                .unwrap()
                .0
                .confirmed
        };
        assert!(confirmed("A person is standing on stairs.", Object::Person));
        assert!(confirmed("A tall young man walks.", Object::Person));
        assert!(confirmed("A white SUV is parked.", Object::Car));
        assert!(!confirmed("A bush next to a person.", Object::Person));
        assert!(!confirmed("No person is visible.", Object::Person));
        assert!(!confirmed("A person sits on a bench.", Object::Dog));
        assert!(!confirmed("A carpet on the floor.", Object::Car));
        assert!(confirmed("A white delivery van is parked.", Object::Truck));
        assert!(confirmed("A black crow stands on grass.", Object::Bird));
        assert!(!confirmed("A teddy bear sits on a bed.", Object::Bear));
        for wrong in [
            "A shadow of a person.",
            "A person's shadow on a wall.",
            "A statue of a man.",
            "A person is not visible.",
            "A coat on a person.",
        ] {
            assert!(!confirmed(wrong, Object::Person), "{wrong}");
        }
        assert!(!confirmed("A sign with a car.", Object::Car));
    }

    #[test]
    fn the_kind_decides() {
        let confirmed = |kind, object| {
            let answer = said("Something dark.", kind);
            understand(&answer, object).unwrap().0.confirmed
        };
        assert!(confirmed("person", Object::Person));
        assert!(!confirmed("cat", Object::Person));
        assert!(!confirmed("thing", Object::Person));
        assert!(!confirmed("other animal", Object::Dog));
        assert!(confirmed("other vehicle", Object::Car), "a van");
        assert!(!confirmed("person", Object::Car));
    }

    #[test]
    fn answers_are_not_trusted() {
        let understand = |answer: &str| understand(answer, Object::Dog);
        let (good, _) = understand(&said(" A black\n\tdog\u{7}  runs. ", "dog")).unwrap();
        assert_eq!(good.text, "A black dog runs.");
        assert!(good.confirmed);
        let (long, _) = understand(&said(&"ž".repeat(5000), "thing")).unwrap();
        assert_eq!(long.text.chars().count(), LONGEST_TEXT);
        for bad in ["", "{}", r#"{"choices":[]}"#, &said(" ", "dog")] {
            assert!(understand(bad).is_err(), "{bad}");
        }
        let chat = r#"{"choices":[{"message":{"content":"Sure! Here is"}}]}"#;
        assert!(understand(chat).is_err());
    }

    fn describer(dir: &tempfile::TempDir, server: &str) -> Describer {
        Describer {
            path: dir.path().join("events.db"),
            state: Arc::default(),
            stop: Arc::default(),
            settings: config::Describe {
                enabled: true,
                server: server.into(),
                model: None,
            },
            recording: None,
            doing: AtomicI64::new(0),
        }
    }

    #[test]
    fn an_event_that_breaks_the_server_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let describer = describer(&dir, "");
        let mut events = Events::open(&describer.path).unwrap();
        events.apply(&event(1)).unwrap();
        events.apply(&event(2)).unwrap();
        events.apply(&event(3)).unwrap();
        let asked = Cell::new(0);
        // Waiting is not what is tested.
        let stop = || describer.stop.store(true, Ordering::Relaxed);
        let errors = RefCell::new(Vec::new());
        describer
            .work(
                |_| None,
                |_| {
                    asked.set(asked.get() + 1);
                    let error = lock(&describer.state.analyzer).describe.error.clone();
                    errors.borrow_mut().push(error);
                    match asked.get() {
                        // The newest comes first and is refused.
                        1 => Err(Trouble::Useless(anyhow!("no"))),
                        2 => Err(Trouble::Broke(anyhow!("crash"))),
                        3 => Ok(said("A bag.", "thing")),
                        _ => {
                            stop();
                            Err(Trouble::Away(anyhow!("away")))
                        }
                    }
                },
            )
            .unwrap();
        assert_eq!(errors.take(), [None, None, Some("crash".into()), None]);
        let status = lock(&describer.state.analyzer).describe.clone();
        assert_eq!(
            (status.failed, status.described, status.doubtful),
            (1, 1, 1)
        );
        let text = |id| events.get(id).unwrap().unwrap().description.map(|d| d.text);
        assert_eq!(text(3), None);
        assert_eq!(text(2), Some("A bag.".into()));
        assert_eq!(events.undescribed_count().unwrap(), 1, "the first waits");
    }

    #[test]
    fn tries_are_counted_for_every_event() {
        let dir = tempfile::tempdir().unwrap();
        let describer = describer(&dir, "");
        let mut events = Events::open(&describer.path).unwrap();
        events.apply(&event(1)).unwrap();
        // Before each further try a newer event comes and is described.
        let asked = Cell::new(0);
        let more = RefCell::new(Events::open(&describer.path).unwrap());
        describer
            .work(
                |_| None,
                |_| {
                    asked.set(asked.get() + 1);
                    match asked.get() {
                        1 | 3 => {
                            let newer = event(10 + asked.get());
                            more.borrow_mut().apply(&newer).unwrap();
                            Err(Trouble::Broke(anyhow!("crash")))
                        }
                        2 | 4 => Ok(said("A dog.", "dog")),
                        5 => {
                            more.borrow_mut().apply(&event(20)).unwrap();
                            Err(Trouble::Broke(anyhow!("crash")))
                        }
                        _ => {
                            describer.stop.store(true, Ordering::Relaxed);
                            Err(Trouble::Away(anyhow!("away")))
                        }
                    }
                },
            )
            .unwrap();
        assert_eq!(events.undescribed_count().unwrap(), 1, "the last one");
        assert_eq!(lock(&describer.state.analyzer).describe.failed, 1);
    }

    #[test]
    fn a_server_that_refuses_everything_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let describer = describer(&dir, "");
        let mut events = Events::open(&describer.path).unwrap();
        for id in 1..=6 {
            events.apply(&event(id)).unwrap();
        }
        let errors = RefCell::new(Vec::new());
        describer
            .work(
                |_| None,
                |_| {
                    let error = lock(&describer.state.analyzer).describe.error.is_some();
                    errors.borrow_mut().push(error);
                    if errors.borrow().len() == 6 {
                        describer.stop.store(true, Ordering::Relaxed);
                    }
                    Err(Trouble::Useless(anyhow!("no")))
                },
            )
            .unwrap();
        assert_eq!(errors.take(), [false, false, false, false, false, true]);
    }

    #[test]
    fn a_real_server_is_asked() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let describer = describer(&dir, &format!("http://{}", listener.local_addr().unwrap()));
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let answers = [
            "200 OK",
            "503 Loading",
            "500 Broken",
            "400 Bad",
            "404 Model",
            "",
        ];
        let thread = std::thread::spawn(move || {
            answers.map(|status| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"{\"a\":1}") {
                    let mut some = [0; 1000];
                    let n = stream.read(&mut some).unwrap();
                    request.extend(&some[..n]);
                }
                if status.is_empty() {
                    // It died while it worked.
                    return String::new();
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi"
                )
                .unwrap();
                String::from_utf8(request).unwrap()
            })
        });
        let ask = || describer.ask(&agent, &json!({ "a": 1 }));
        assert_eq!(ask().unwrap(), "hi");
        assert!(matches!(ask(), Err(Trouble::Away(_))));
        assert!(matches!(ask(), Err(Trouble::Broke(_))));
        assert!(matches!(ask(), Err(Trouble::Useless(_))));
        assert!(matches!(ask(), Err(Trouble::Away(_))), "wrong settings");
        assert!(matches!(ask(), Err(Trouble::Broke(_))), "it crashed");
        let requests = thread.join().unwrap();
        assert!(requests[0].starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(matches!(ask(), Err(Trouble::Away(_))), "nobody is there");
    }

    #[test]
    fn a_picture_is_cut_out_once_however_long_nobody_answers() {
        let dir = tempfile::tempdir().unwrap();
        let describer = describer(&dir, "");
        let mut events = Events::open(&describer.path).unwrap();
        events.apply(&event(1)).unwrap();
        let (cut, asked) = (Cell::new(0), Cell::new(0));
        let sharp = |_: &Event| {
            cut.set(cut.get() + 1);
            None
        };
        let away = |_: &Value| {
            asked.set(asked.get() + 1);
            if asked.get() == 2 {
                describer.stop.store(true, Ordering::Relaxed);
            }
            Err(Trouble::Away(anyhow!("nobody is there")))
        };
        describer.work(sharp, away).unwrap();
        assert_eq!((asked.get(), cut.get()), (2, 1));
    }
}
