//! Decides what is worth a message.

use std::collections::{BTreeMap, HashMap};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use config::{Camera, Config, Notify};
use events::{AnalyzerStatus, Bookmark, DetectState, DetectStatus, Event};
use index::{CameraStatus, RecorderStatus, State};
use serde_json::{Value, json};

use crate::follow::{Follower, checked, doubted, settled};
use crate::mode::Mode;
use crate::title;

/// Cameras drop out for a moment all the time.
const TROUBLE_MS: i64 = 120_000;
/// Who rings has been seen a moment before, or still is.
const NEAR_MS: i64 = 10_000;
/// A bell that is reported later than this does not call anybody to the door.
const LATE_MS: i64 = 600_000;
/// The recorder writes its status every few seconds.
const SILENT_MS: i64 = 60_000;
/// The last seconds are not in a finished file yet.
const RECORDED_MS: i64 = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub rule: Notify,
    pub title: String,
    pub text: String,
    /// Address to open.
    pub link: Option<String>,
    /// Its number, to find a picture of it.
    pub event: Option<i64>,
    /// If there is no such event, what this camera saw at that time is a picture, too.
    pub scene: Option<(String, i64)>,
    /// A JPEG.
    pub picture: Option<Vec<u8>>,
    pub urgent: Urgent,
    /// Everything else for programs.
    pub details: Value,
}

impl Message {
    /// The body for [`config::Format::Json`].
    pub fn json(&self) -> Value {
        json!({
            "title": self.title,
            "text": self.text,
            "link": self.link,
            "alarm": self.urgent == Urgent::Alarm,
            "picture": self.picture.as_ref().map(|p| BASE64_STANDARD.encode(p)),
            "event": self.details.get("event"),
            "bookmark": self.details.get("bookmark"),
            "trouble": self.details.get("trouble"),
            "day": self.details.get("day"),
        })
    }
}

/// To see whether messages arrive. That of an alarm sounds like one, because whoever sets
/// one up wants to know whether it would wake them.
pub fn trial(rule: &Notify) -> Message {
    let title = format!("{} can reach you", config::TITLE);
    Message {
        rule: rule.clone(),
        title: titled(rule, title),
        text: "This is a trial. Events will look like this.".into(),
        link: rule.web.clone(),
        event: None,
        scene: None,
        picture: None,
        urgent: urgency(rule),
        details: json!({}),
    }
}

fn titled(rule: &Notify, title: String) -> String {
    if rule.alarm {
        format!("Alarm: {title}")
    } else {
        title
    }
}

fn urgency(rule: &Notify) -> Urgent {
    if rule.alarm {
        Urgent::Alarm
    } else {
        Urgent::No
    }
}

/// How much it matters that somebody sees it at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgent {
    No,
    Yes,
    /// Somebody asked to be woken for it.
    Alarm,
}

#[derive(Debug, Default)]
pub struct Rules {
    /// The rules as they were the last time.
    known: Option<Vec<Notify>>,
    /// When a rule was last used for a camera.
    told: HashMap<(String, String), i64>,
    /// The same for what other programs say: the rule, the camera and the text.
    rung: HashMap<(String, String, String), i64>,
    /// Troubles that have been reported, with the first moment they were seen.
    troubles: BTreeMap<String, Trouble>,
    /// Why recordings are not copied to another place.
    uncopied: Option<String>,
}

/// What the analysis says about itself and about each camera.
pub type Detection = (AnalyzerStatus, BTreeMap<String, DetectStatus>);

#[derive(Debug)]
struct Trouble {
    since_ms: i64,
    reported: bool,
}

/// Something that does not work: a name for it and what to say.
struct Broken {
    key: String,
    camera: Option<String>,
    title: String,
    again: String,
    text: String,
}

fn wants(rule: &Notify, event: &Event, cameras: &[Camera]) -> bool {
    fn any<T: PartialEq>(list: &[T], item: &T) -> bool {
        list.is_empty() || list.contains(item)
    }
    rule.covers(&event.camera, cameras)
        && any(&rule.objects, &event.object)
        && event.passed(&rule.came_from, &rule.zones)
        && rule.min_kmh.is_none_or(|least| {
            event
                .speed
                .as_ref()
                .is_some_and(|s| s.kmh >= f64::from(least))
        })
}

/// Which of these events, the oldest first, would have been told. Whether
/// somebody was at home then is not known, so it does not count.
pub fn rehearse<'a>(
    rule: &Notify,
    events: &'a [Event],
    cameras: &[Camera],
    second_check: bool,
) -> Vec<&'a Event> {
    let mut told: HashMap<&str, i64> = HashMap::new();
    #[allow(clippy::cast_possible_truncation, reason = "checked in config")]
    let pause = (rule.pause_s * 1000.0) as i64;
    let mut wanted = Vec::new();
    for event in events {
        let doubted = event.description.as_ref().is_some_and(|d| !d.confirmed);
        let last = told.get(event.camera.as_str());
        let soon = last.is_some_and(|t| event.start_ms - t < pause);
        let fits = wants(rule, event, cameras) && rule.awake(event.start_ms);
        if !fits || soon || (rule.checked && second_check && doubted) {
            continue;
        }
        told.insert(&event.camera, event.start_ms);
        wanted.push(event);
    }
    wanted
}

fn camera_title(config: &Config, name: &str) -> String {
    let known = config.cameras.iter().find(|c| c.name == name);
    known.map_or_else(|| name.to_owned(), |c| c.title.clone())
}

impl Rules {
    /// Messages about events. Whoever reads the database adds the pictures.
    pub fn events(
        &mut self,
        now_ms: i64,
        config: &Config,
        mode: &Mode,
        follower: &mut Follower,
    ) -> Vec<Message> {
        let mut messages = Vec::new();
        let rules = config.notify.iter().filter(|r| r.enabled && r.events);
        let rules: Vec<_> = rules.collect();
        // Whoever sets up a rule wants to hear about what comes, not what has been.
        if let Some(known) = &self.known {
            for rule in rules.iter().filter(|r| !known.contains(r)) {
                for followed in follower.open.values_mut() {
                    followed.done.insert(rule.name.clone());
                }
            }
        }
        self.known = Some(rules.iter().map(|r| (*r).clone()).collect());
        for followed in follower.open.values_mut() {
            let event = &followed.event;
            // It is only kept in case that it goes on.
            if settled(event, now_ms) {
                continue;
            }
            for rule in &rules {
                if followed.done.contains(&rule.name) || !wants(rule, event, &config.cameras) {
                    continue;
                }
                let waits = rule.checked && config.describe.is_some();
                if waits && !checked(followed, now_ms) {
                    continue;
                }
                // Nobody was there, but somebody may still come before it is over.
                if rule.checked && doubted(followed) {
                    continue;
                }
                followed.done.insert(rule.name.clone());
                let place = (rule.name.clone(), event.camera.clone());
                #[allow(clippy::cast_possible_truncation, reason = "checked in config")]
                let pause = (rule.pause_s * 1000.0) as i64;
                let soon = self
                    .told
                    .get(&place)
                    .is_some_and(|t| lately(*t, now_ms, pause));
                let wanted = rule.awake(event.start_ms) && mode.lets(rule, event.start_ms, now_ms);
                if soon || !wanted {
                    continue;
                }
                self.told.insert(place, now_ms);
                messages.push(about(rule, event, config));
            }
        }
        messages
    }

    /// Messages about moments that another program has marked. Whoever is seen there
    /// at that time is told as well.
    pub fn marked(
        &mut self,
        now_ms: i64,
        config: &Config,
        mode: &Mode,
        follower: &Follower,
        marks: &[Bookmark],
    ) -> Vec<Message> {
        let mut messages = Vec::new();
        // The longest pause is a day.
        self.rung
            .retain(|_, told_ms| lately(*told_ms, now_ms, 86_400_000));
        for mark in marks.iter().filter(|m| now_ms - m.end_ms < LATE_MS) {
            let rules = config.notify.iter();
            for rule in rules.filter(|r| r.enabled && r.wants_bookmark(&mark.text)) {
                let here = rule.covers(&mark.camera, &config.cameras);
                let wanted = rule.awake(mark.start_ms) && mode.lets(rule, mark.start_ms, now_ms);
                let what = (rule.name.clone(), mark.camera.clone(), mark.text.clone());
                #[allow(clippy::cast_possible_truncation, reason = "checked in config")]
                let pause = (rule.pause_s * 1000.0) as i64;
                let soon = self
                    .rung
                    .get(&what)
                    .is_some_and(|t| lately(*t, now_ms, pause));
                if !here || !wanted || soon {
                    continue;
                }
                self.rung.insert(what, now_ms);
                messages.push(rung(rule, mark, seen_at(follower, mark), config));
            }
        }
        messages
    }

    /// An error of a disk is over at once and only remembered. Whoever was told
    /// before the program started again is not told a second time, except when the
    /// disk fails again.
    pub fn a_disk_failed(&mut self, at_ms: i64, begun_ms: i64) {
        const ASSUMED: i64 = 0;
        let known = self.troubles.get(FAILING);
        if at_ms < begun_ms && known.is_none() {
            let told = Trouble {
                since_ms: ASSUMED,
                reported: true,
            };
            self.troubles.insert(FAILING.to_owned(), told);
        } else if at_ms >= begun_ms && known.is_some_and(|t| t.since_ms == ASSUMED) {
            self.troubles.remove(FAILING);
        }
    }

    /// What has been wrong for a while with the copies in another place.
    pub fn copies_fail(&mut self, why: Option<String>) {
        self.uncopied = why;
    }

    /// Messages about cameras, the recorder and the detection that stopped or work
    /// again. Without `detection` there is none. `failing_disk` is what is wrong
    /// with a disk that still works.
    pub fn troubles(
        &mut self,
        now_ms: i64,
        config: &Config,
        recorder: &RecorderStatus,
        cameras: &[(String, CameraStatus)],
        detection: Option<&Detection>,
        failing_disk: Option<&str>,
    ) -> Vec<Message> {
        let mut broken = broken(now_ms, config, recorder, cameras);
        if let Some(detection) = detection {
            broken.extend(unwatched(now_ms, config, detection, cameras));
        }
        let failing = Broken {
            key: FAILING.into(),
            camera: None,
            title: "A disk may be failing".into(),
            again: "The disk has had no new error for a day".into(),
            text: failing_disk.unwrap_or_default().to_owned(),
        };
        broken.push((failing, failing_disk.is_some()));
        let uncopied = Broken {
            key: UNCOPIED.into(),
            camera: None,
            title: "Recordings are not copied to the other place".into(),
            again: "Recordings are copied to the other place again".into(),
            text: self.uncopied.clone().unwrap_or_default(),
        };
        broken.push((uncopied, self.uncopied.is_some()));
        let mut messages = Vec::new();
        let mut tell = |title: &str, text: &str, b: &Broken, over: bool| {
            let rules = config.notify.iter().filter(|r| r.enabled && r.troubles);
            for rule in rules {
                let link = b
                    .camera
                    .as_ref()
                    .map_or("#system".into(), |c| format!("#camera/{c}"));
                messages.push(Message {
                    rule: rule.clone(),
                    title: title.to_owned(),
                    text: text.to_owned(),
                    link: linked(rule, &link),
                    event: None,
                    // What is in front of the camera says more than words.
                    scene: (b.camera.clone())
                        .filter(|c| !over && view_of(c) == b.key)
                        .map(|c| (c, now_ms - RECORDED_MS)),
                    picture: None,
                    urgent: if over { Urgent::No } else { Urgent::Yes },
                    details: json!({ "trouble": { "camera": b.camera, "over": over } }),
                });
            }
        };
        for (b, is) in &broken {
            if !is {
                if self.troubles.remove(&b.key).is_some_and(|t| t.reported) {
                    tell(&b.again, "", b, true);
                }
                continue;
            }
            let trouble = self.troubles.entry(b.key.clone()).or_insert(Trouble {
                since_ms: now_ms,
                reported: false,
            });
            if !trouble.reported && now_ms - trouble.since_ms >= TROUBLE_MS {
                trouble.reported = true;
                tell(&b.title, &b.text, b, false);
            }
        }
        // Except for cameras that were removed. While the recorder does not run,
        // nothing is known about them, so what has been told still holds.
        let known = |key: &String, trouble: &Trouble| {
            let mut names = cameras.iter().map(|(name, _)| name);
            // Time in which nobody looked does not count as time without detection.
            let unwatched = |name: &String| {
                trouble.reported
                    && detects(config, name)
                    && (unwatched_of(name) == *key || view_of(name) == *key)
            };
            key == PROBLEM
                || broken.iter().any(|(b, _)| b.key == *key)
                || names.clone().any(|name| trouble_of(name) == *key)
                || detection.is_some() && (key == DETECTION || names.any(unwatched))
        };
        self.troubles.retain(|key, trouble| known(key, trouble));
        messages
    }
}

/// What the recorder itself reports. No camera can be called like this.
const PROBLEM: &str = "disk";

/// A disk that still works.
const FAILING: &str = "failing disk";
const UNCOPIED: &str = "copies";
/// The analysis as a whole.
const DETECTION: &str = "detection";

fn detects(config: &Config, camera: &str) -> bool {
    let mut cameras = config.cameras.iter();
    cameras.any(|c| c.name == camera && c.detect.is_some())
}

fn trouble_of(camera: &str) -> String {
    format!("camera {camera}")
}

fn unwatched_of(camera: &str) -> String {
    format!("detection {camera}")
}

fn view_of(camera: &str) -> String {
    format!("view {camera}")
}

fn broken(
    now_ms: i64,
    config: &Config,
    recorder: &RecorderStatus,
    cameras: &[(String, CameraStatus)],
) -> Vec<(Broken, bool)> {
    let silent = now_ms - recorder.heartbeat_ms > SILENT_MS;
    let mut all = vec![(
        Broken {
            key: "recorder".into(),
            camera: None,
            title: "Nothing is being recorded".into(),
            again: "Recording works again".into(),
            text: "The recorder does not run.".into(),
        },
        silent,
    )];
    // What a recorder that does not run has said is old.
    if !silent {
        let broken = Broken {
            key: PROBLEM.into(),
            camera: None,
            title: "The recorder has a problem".into(),
            again: "The recorder has no problem any more".into(),
            text: recorder.error.clone().unwrap_or_default(),
        };
        all.push((broken, recorder.error.is_some()));
    }
    for (name, status) in cameras.iter().filter(|_| !silent) {
        let title = camera_title(config, name);
        let broken = Broken {
            key: trouble_of(name),
            camera: Some(name.clone()),
            title: format!("{title} is not being recorded"),
            again: format!("{title} is recorded again"),
            text: status.error.clone().unwrap_or_default(),
        };
        all.push((broken, status.state != State::Recording));
    }
    all
}

/// Without this a phone that is silent looks as if nothing had happened.
fn unwatched(
    now_ms: i64,
    config: &Config,
    (analyzer, seen): &Detection,
    cameras: &[(String, CameraStatus)],
) -> Vec<(Broken, bool)> {
    let silent = now_ms - analyzer.heartbeat_ms > SILENT_MS;
    let reason = match &analyzer.error {
        Some(error) if !silent => error,
        _ => "The analysis does not run.",
    };
    let dead = silent || analyzer.error.is_some();
    // One that ends again and again looks well after each start. So for a while it
    // is neither well nor broken, and whatever was wrong before goes on.
    if !dead && now_ms - analyzer.started_ms < TROUBLE_MS {
        return Vec::new();
    }
    let reason = reason.trim_end_matches('.');
    let mut all = vec![(
        Broken {
            key: DETECTION.into(),
            camera: None,
            title: "Nobody is being noticed".into(),
            again: "Detection works again".into(),
            text: format!("{reason}. There are no messages about people or cars until it works."),
        },
        dead,
    )];
    // Of a camera that is not recorded the recorder tells. Whether it is watched
    // again is known only when it is back.
    for (name, _) in cameras
        .iter()
        .filter(|(_, status)| !dead && status.state == State::Recording)
    {
        if !detects(config, name) {
            continue;
        }
        let title = camera_title(config, name);
        let status = seen.get(name);
        let broken = Broken {
            key: unwatched_of(name),
            camera: Some(name.clone()),
            title: format!("{title} is recorded, but nobody is noticed there"),
            again: format!("Detection works again at {title}"),
            text: status.and_then(|s| s.error.clone()).unwrap_or_default(),
        };
        let watched = status.is_some_and(|s| s.state == DetectState::Running);
        all.push((broken, !watched));
        // Without pictures nobody knows what it shows.
        if !watched {
            continue;
        }
        let covered = Broken {
            key: view_of(name),
            camera: Some(name.clone()),
            title: format!("{title} may be covered or turned"),
            // It was uncovered, or somebody or a whole day says that it is right.
            again: format!("What {title} shows counts as usual again"),
            text: "Its picture is unlike all that it has shown before. If it should be like this, \
                   say so on the page of the camera."
                .into(),
        };
        let unusual = status.is_some_and(|s| s.unusual_ms.is_some());
        all.push((covered, unusual));
    }
    all
}

/// A clock that was ahead for a moment must not keep a bell silent until then.
fn lately(told_ms: i64, now_ms: i64, pause_ms: i64) -> bool {
    (0..pause_ms).contains(&(now_ms - told_ms))
}

pub(crate) fn linked(rule: &Notify, place: &str) -> Option<String> {
    let web = rule.web.as_deref()?.trim_end_matches('/');
    Some(format!("{web}/{place}"))
}

/// Who or what it was, as well as it is known.
fn name_of(event: &Event) -> String {
    let known = &event.recognised;
    let name = known.name.clone().or_else(|| known.plate_name.clone());
    name.unwrap_or_else(|| title(event.object))
}

fn about(rule: &Notify, event: &Event, config: &Config) -> Message {
    let camera = camera_title(config, &event.camera);
    let time = rule.time_of_day(event.start_ms);
    let mut zones: Vec<&str> = Vec::new();
    for zone in &event.zones {
        if !zones.contains(&zone.as_str()) {
            zones.push(zone);
        }
    }
    let mut seen = match zones.as_slice() {
        [] => format!("Seen at {time}."),
        zones => format!("Seen at {time} in {}.", zones.join(", ")),
    };
    if let Some(speed) = &event.speed {
        // While it is still there, it may become faster.
        let about = if event.end_ms.is_some() {
            "About"
        } else {
            "At least"
        };
        seen = format!("{seen} {about} {:.0} km/h.", speed.kmh);
    }
    let known = &event.recognised;
    if let Some(plate) = &known.plate {
        seen = format!("{seen} Number plate {plate}.");
    }
    let name = name_of(event);
    let text = match &event.description {
        Some(d) => format!("{} {seen}", d.text),
        None => seen,
    };
    let mut details = serde_json::to_value(event).unwrap_or_default();
    if let Some(details) = details.as_object_mut() {
        details.insert("camera_title".into(), camera.clone().into());
    }
    Message {
        rule: rule.clone(),
        title: titled(rule, format!("{name} at {camera}")),
        text,
        link: linked(
            rule,
            &format!("#camera/{}/{}", event.camera, event.start_ms),
        ),
        event: Some(event.id),
        scene: None,
        picture: None,
        urgent: urgency(rule),
        details: json!({ "event": details }),
    }
}

/// Whoever was there at that moment. A person rings rather than a parked car.
fn seen_at<'a>(follower: &'a Follower, mark: &Bookmark) -> Option<&'a Event> {
    let near = |e: &&Event| {
        e.camera == mark.camera
            && e.start_ms <= mark.end_ms + NEAR_MS
            && e.last_ms >= mark.start_ms - NEAR_MS
    };
    let events = follower.open.values().filter(|f| !doubted(f));
    events
        .map(|f| &f.event)
        .filter(near)
        .max_by_key(|e| (e.object == config::Object::Person, e.last_ms, e.id))
}

fn rung(rule: &Notify, mark: &Bookmark, seen: Option<&Event>, config: &Config) -> Message {
    let camera = camera_title(config, &mark.camera);
    let what = match mark.text.as_str() {
        "" => "Something",
        text => text,
    };
    let mut text = format!("At {}", rule.time_of_day(mark.start_ms));
    if let Some(source) = &mark.source {
        text = format!("{text}, reported by {source}");
    }
    text.push('.');
    if let Some(event) = seen {
        text = format!("{text} Seen there: {}.", name_of(event));
    }
    let mut details = serde_json::to_value(mark).unwrap_or_default();
    if let Some(details) = details.as_object_mut() {
        details.insert("camera_title".into(), camera.clone().into());
    }
    Message {
        rule: rule.clone(),
        title: format!("{what} at {camera}"),
        text,
        link: linked(rule, &format!("#camera/{}/{}", mark.camera, mark.start_ms)),
        event: seen.map(|e| e.id),
        scene: Some((mark.camera.clone(), mark.start_ms)),
        picture: None,
        urgent: Urgent::No,
        details: json!({ "bookmark": details }),
    }
}

#[cfg(test)]
mod tests {
    use config::Object;
    use events::{Description, Events};

    use super::*;
    use crate::follow::tests::{T0, event, put};

    fn config(rule: &str, describe: bool) -> Config {
        let describe = if describe {
            "[describe]\nserver = \"http://127.0.0.1:8081\"\n"
        } else {
            ""
        };
        let text = format!(
            "[storage]\nrecordings = \"/r\"\ndata = \"/d\"\n{describe}\
             [[camera]]\nname = \"gate\"\ntitle = \"Front gate\"\ngroup = \"Inside\"\nmain = \"rtsp://10.0.0.1/a\"\n\
             sub = \"rtsp://10.0.0.1/b\"\n\
             [[notify]]\nname = \"phone\"\nurl = \"https://ntfy.sh/x\"\nweb = \"http://nvr:8080/\"\n{rule}"
        );
        Config::parse(&text, |_| None).unwrap()
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        db: Events,
        follower: Follower,
        rules: Rules,
        config: Config,
        mode: Mode,
    }

    impl Fixture {
        fn new(rule: &str, describe: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = Events::open(&dir.path().join("events.db")).unwrap();
            let mut follower = Follower::default();
            follower.look(T0, &db, None).unwrap();
            Self {
                _dir: dir,
                db,
                follower,
                rules: Rules::default(),
                config: config(rule, describe),
                mode: Mode::default(),
            }
        }
        fn look(&mut self, now_ms: i64) -> Vec<Message> {
            self.follower.look(now_ms, &self.db, None).unwrap();
            let (config, mode) = (&self.config, &self.mode);
            self.rules.events(now_ms, config, mode, &mut self.follower)
        }
        fn describe(&mut self, id: i64, text: &str, confirmed: bool, object: Option<Object>) {
            let text = text.to_owned();
            let seen = Description { text, confirmed };
            self.db.described(id, Some(&seen), object).unwrap();
        }
    }

    #[test]
    fn messages_say_who_it_was() {
        let f = Fixture::new("", false);
        let mut car = event(1, T0);
        car.object = Object::Car;
        car.recognised.plate = Some("1AB2345".into());
        let message = about(&f.config.notify[0], &car, &f.config);
        assert_eq!(message.title, "Car at Front gate");
        assert!(message.text.ends_with("Number plate 1AB2345."));
        car.recognised.plate_name = Some("Our car".into());
        let message = about(&f.config.notify[0], &car, &f.config);
        assert_eq!(message.title, "Our car at Front gate");
        assert_eq!(message.details["event"]["recognised"]["plate"], "1AB2345");
    }

    #[test]
    fn an_alarm_is_about_a_group_and_only_while_nobody_is_there() {
        let rule = "objects = [\"person\"]\ngroups = [\"Inside\"]\nwhen = \"away\"\nalarm = true";
        let mut f = Fixture::new(rule, false);
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 1000), [], "somebody is at home");
        f.mode.away = true;
        f.mode.since_ms = T0 + 20_000;
        put(&mut f.db, event(2, T0 + 90_000));
        let elsewhere = Event {
            camera: "yard".into(),
            ..event(3, T0 + 90_000)
        };
        put(&mut f.db, elsewhere);
        let told = f.look(T0 + 91_000);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].title, "Alarm: Person at Front gate");
        assert_eq!(told[0].urgent, Urgent::Alarm);
        assert_eq!(told[0].json()["alarm"], true);
        let tried = trial(&f.config.notify[0]);
        assert_eq!(
            tried.urgent,
            Urgent::Alarm,
            "nobody would know how it rings"
        );
        assert!(tried.title.starts_with("Alarm: "), "{}", tried.title);
        // What a doorbell or a camera that failed says is none.
        let usual = Fixture::new("", false);
        let message = about(&usual.config.notify[0], &event(1, T0), &usual.config);
        assert_eq!(message.urgent, Urgent::No);
        assert_eq!(message.title, "Person at Front gate");
        assert_eq!(trial(&usual.config.notify[0]).urgent, Urgent::No);
    }

    #[test]
    fn a_cat_taken_for_a_person_wakes_nobody() {
        let mut f = Fixture::new("objects = [\"person\"]\npause_s = 0", true);
        for id in 1..=3 {
            put(&mut f.db, event(id, T0));
        }
        assert_eq!(f.look(T0 + 1000), []);
        f.describe(1, "A cat walks by.", true, Some(Object::Cat));
        f.describe(2, "An empty yard.", false, None);
        f.describe(3, "A man with a parcel.", true, None);
        let messages = f.look(T0 + 8000);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].title, "Person at Front gate");
        assert!(
            messages[0]
                .text
                .starts_with("A man with a parcel. Seen at 21:30")
        );
        let link = format!("http://nvr:8080/#camera/gate/{T0}");
        assert_eq!(messages[0].link.as_deref(), Some(link.as_str()));
        assert_eq!(f.look(T0 + 9000), []);
    }

    #[test]
    fn nobody_waits_longer_than_a_minute() {
        let mut f = Fixture::new("", true);
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 59_000).len(), 0);
        assert_eq!(f.look(T0 + 60_000).len(), 1);
        // Without a language model, or when told not to wait, it is sent at once.
        for (rule, describe) in [("", false), ("checked = false", true)] {
            let mut f = Fixture::new(rule, describe);
            put(&mut f.db, event(1, T0));
            assert_eq!(f.look(T0 + 1000).len(), 1, "{rule}");
        }
    }

    #[test]
    fn a_zone_may_be_entered_later() {
        let mut f = Fixture::new("zones = [\"Drive\"]", false);
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 1000), []);
        let inside = Event {
            zones: vec!["Drive".into()],
            ..event(1, T0)
        };
        put(&mut f.db, inside);
        let messages = f.look(T0 + 2000);
        assert_eq!(messages[0].text, "Seen at 21:30 in Drive.");
    }

    #[test]
    fn coming_in_is_told_and_going_out_is_not() {
        let rule = "zones = [\"Drive\"]\ncame_from = [\"Street\"]";
        let went = |id, zones: &[&str]| Event {
            zones: zones.iter().map(|z| (*z).to_owned()).collect(),
            ..event(id, T0)
        };
        let mut f = Fixture::new(rule, false);
        for zones in [&["Street"][..], &["Drive"], &["Drive", "Street"]] {
            put(&mut f.db, went(1, zones));
            assert_eq!(f.look(T0 + 1000), [], "{zones:?}");
        }
        put(&mut f.db, went(2, &["Street", "Steps", "Drive", "Street"]));
        let messages = f.look(T0 + 2000);
        assert_eq!(messages[0].text, "Seen at 21:30 in Street, Steps, Drive.");
    }

    #[test]
    fn only_who_drives_fast_is_told() {
        let mut f = Fixture::new("min_kmh = 50", false);
        let drove = |kmh: f64| Event {
            object: Object::Car,
            speed: Some(events::Speed {
                kmh,
                zone: "Road".into(),
            }),
            ..event(1, T0)
        };
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 1000), []);
        put(&mut f.db, drove(49.9));
        assert_eq!(f.look(T0 + 2000), []);
        put(&mut f.db, drove(61.6));
        let messages = f.look(T0 + 3000);
        assert_eq!(messages[0].text, "Seen at 21:30. At least 62 km/h.");
        assert_eq!(f.look(T0 + 4000), []);
        let through = Event {
            id: 2,
            start_ms: T0 + 600_000,
            end_ms: Some(T0 + 604_000),
            ..drove(61.6)
        };
        put(&mut f.db, through);
        let messages = f.look(T0 + 605_000);
        assert_eq!(messages[0].text, "Seen at 21:40. About 62 km/h.");
    }

    #[test]
    fn an_event_that_goes_on_can_still_enter_a_zone() {
        let mut f = Fixture::new("zones = [\"Drive\"]", false);
        let state = |end_ms, zones: &[&str]| Event {
            end_ms,
            zones: zones.iter().map(|z| (*z).to_owned()).collect(),
            ..event(1, T0)
        };
        put(&mut f.db, state(Some(T0 + 1000), &[]));
        assert_eq!(f.look(T0 + 2000), []);
        assert_eq!(f.look(T0 + 400_000), []);
        put(&mut f.db, state(None, &["Drive"]));
        assert_eq!(f.look(T0 + 401_000).len(), 1);
        assert_eq!(f.look(T0 + 402_000), []);
    }

    #[test]
    fn a_new_rule_tells_nothing_about_the_past() {
        let mut f = Fixture::new("objects = [\"cat\"]", false);
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 1000), []);
        // Now it is about everything.
        f.config = config("", false);
        assert_eq!(f.look(T0 + 2000), []);
        put(&mut f.db, event(2, T0 + 2500));
        assert_eq!(f.look(T0 + 3000).len(), 1);
    }

    #[test]
    fn troubles_of_a_camera_outlast_a_restart_of_the_recorder() {
        let mut f = Fixture::new("troubles = true", false);
        let camera = |state| {
            let status = CameraStatus {
                state,
                ..Default::default()
            };
            [("gate".to_owned(), status)]
        };
        let mut look = |after_s: i64, recorder_s: i64, state| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: T0 + recorder_s * 1000,
                ..Default::default()
            };
            let told = f
                .rules
                .troubles(now, &f.config, &recorder, &camera(state), None, None);
            told.into_iter().map(|m| m.title).collect::<Vec<_>>()
        };
        assert_eq!(look(0, 0, State::Waiting), [""; 0]);
        let broken = "Front gate is not being recorded";
        assert_eq!(look(130, 130, State::Waiting), [broken]);
        // The recorder is away for a while. It is not told a second time.
        assert_eq!(look(230, 130, State::Waiting), [""; 0]);
        assert_eq!(look(240, 240, State::Waiting), [""; 0]);
        assert_eq!(look(400, 400, State::Waiting), [""; 0]);
        assert_eq!(look(500, 400, State::Waiting), [""; 0]);
        let works = "Front gate is recorded again";
        assert_eq!(look(510, 510, State::Recording), [works]);
    }

    #[test]
    fn a_covered_camera_is_told_with_a_picture() {
        let mut f = Fixture::new("troubles = true", false);
        let mut look = |after_s: i64, state, unusual: bool| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let status = CameraStatus {
                state: State::Recording,
                ..Default::default()
            };
            let analyzer = AnalyzerStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let gate = DetectStatus {
                state,
                unusual_ms: unusual.then_some(T0),
                ..Default::default()
            };
            let seen = (analyzer, BTreeMap::from([("gate".to_owned(), gate)]));
            let cameras = [("gate".to_owned(), status)];
            let told = (f.rules).troubles(now, &f.config, &recorder, &cameras, Some(&seen), None);
            told.into_iter()
                .map(|m| (m.title, m.scene.map(|(_, ms)| ms)))
                .collect::<Vec<_>>()
        };
        use DetectState::{Running, Waiting};
        assert_eq!(look(0, Running, false), []);
        assert_eq!(look(10, Running, true), []);
        let covered = "Front gate may be covered or turned".to_owned();
        let scene = Some(T0 + 130_000 - RECORDED_MS);
        assert_eq!(look(130, Running, true), [(covered, scene)]);
        assert_eq!(look(300, Running, true), []);
        // Without pictures nobody knows, so nothing is over.
        assert_eq!(look(310, Waiting, true), []);
        assert_eq!(look(320, Running, true), []);
        let again = "What Front gate shows counts as usual again".to_owned();
        assert_eq!(look(330, Running, false), [(again, None)]);
    }

    #[test]
    fn a_silent_detection_is_told() {
        let mut f = Fixture::new("troubles = true", false);
        let watching = |heartbeat_s: i64, state, error: Option<&str>| -> Detection {
            let analyzer = AnalyzerStatus {
                heartbeat_ms: T0 + heartbeat_s * 1000,
                error: error.map(str::to_owned),
                ..Default::default()
            };
            let gate = DetectStatus {
                state,
                error: (state != DetectState::Running).then(|| "no route to host".to_owned()),
                ..Default::default()
            };
            (analyzer, BTreeMap::from([("gate".to_owned(), gate)]))
        };
        let mut look = |after_s: i64, camera, detection: Option<Detection>| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let status = CameraStatus {
                state: camera,
                ..Default::default()
            };
            let cameras = [("gate".to_owned(), status)];
            let config = &f.config;
            let told =
                (f.rules).troubles(now, config, &recorder, &cameras, detection.as_ref(), None);
            told.into_iter()
                .map(|m| (m.title, m.text))
                .collect::<Vec<_>>()
        };
        let titles = |told: Vec<(String, String)>| -> Vec<String> {
            told.into_iter().map(|(title, _)| title).collect()
        };
        use DetectState::{Running, Waiting};
        let on = State::Recording;
        assert_eq!(look(0, on, Some(watching(0, Running, None))), []);
        // An update or new settings take less than this.
        assert_eq!(look(70, on, Some(watching(0, Running, None))), []);
        let told = look(191, on, Some(watching(0, Running, None)));
        assert_eq!(told[0].0, "Nobody is being noticed");
        assert!(told[0].1.starts_with("The analysis does not run."));
        assert_eq!(told.len(), 1);
        let again = look(200, on, Some(watching(200, Running, None)));
        assert_eq!(titles(again), ["Detection works again"]);

        let lost = || Some("the card is gone");
        assert_eq!(look(210, on, Some(watching(210, Running, lost()))), []);
        let told = look(331, on, Some(watching(331, Running, lost())));
        assert!(told[0].1.starts_with("the card is gone"), "{told:?}");
        look(340, on, Some(watching(340, Running, None)));

        // Only the small stream of one camera.
        assert_eq!(look(350, on, Some(watching(350, Waiting, None))), []);
        let told = look(471, on, Some(watching(471, Waiting, None)));
        assert_eq!(told[0].1, "no route to host");
        // The whole camera goes and comes back. Nobody was noticed in between.
        let off = State::Waiting;
        assert_eq!(look(480, off, Some(watching(480, Waiting, None))), []);
        let told = look(601, off, Some(watching(601, Waiting, None)));
        assert_eq!(titles(told), ["Front gate is not being recorded"]);
        let told = look(610, on, Some(watching(610, Waiting, None)));
        assert_eq!(titles(told), ["Front gate is recorded again"]);
        let told = look(620, on, Some(watching(620, Running, None)));
        assert_eq!(titles(told), ["Detection works again at Front gate"]);
        // Whoever does without detection hears nothing about it.
        assert_eq!(look(900, on, None), []);
    }

    #[test]
    fn copies_that_fail_are_told() {
        let mut f = Fixture::new("troubles = true", false);
        let mut look = |after_s: i64, why: Option<&str>| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            f.rules.copies_fail(why.map(str::to_owned));
            let told = f.rules.troubles(now, &f.config, &recorder, &[], None, None);
            told.into_iter()
                .map(|m| (m.title, m.text))
                .collect::<Vec<_>>()
        };
        let why = Some("the server cannot be reached");
        assert_eq!(look(0, why), []);
        let told = look(130, why);
        assert_eq!(told[0].0, "Recordings are not copied to the other place");
        assert_eq!(Some(told[0].1.as_str()), why);
        assert_eq!(look(200, why), []);
        let again = "Recordings are copied to the other place again";
        assert_eq!(look(210, None), [(again.to_owned(), String::new())]);
    }

    #[test]
    fn a_failing_disk_is_told_once_while_recording_goes_on() {
        let mut f = Fixture::new("troubles = true", false);
        let mut look = |after_s: i64, disk: Option<&str>| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let told = f.rules.troubles(now, &f.config, &recorder, &[], None, disk);
            told.into_iter()
                .map(|m| (m.title, m.text))
                .collect::<Vec<_>>()
        };
        let text = Some("The disk with recordings did not answer in time.");
        assert_eq!(look(0, text), []);
        let told = look(130, text);
        assert_eq!(told[0].0, "A disk may be failing");
        assert_eq!(Some(told[0].1.as_str()), text);
        assert_eq!(look(4000, text), []);
        assert_eq!(look(90_000, None).len(), 1);
        assert_eq!(look(90_010, None), []);
        // The program starts again, and the error is still remembered.
        f.rules = Rules::default();
        f.rules.a_disk_failed(T0 - 1, T0);
        let mut look = |after_s: i64, disk: Option<&str>| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let told = f.rules.troubles(now, &f.config, &recorder, &[], None, disk);
            told.into_iter().map(|m| m.title).collect::<Vec<_>>()
        };
        assert_eq!(look(0, text), Vec::<String>::new());
        assert_eq!(look(130, text), Vec::<String>::new());
        let over = look(4000, None);
        assert_eq!(over, ["The disk has had no new error for a day"]);
        // It fails again before that.
        f.rules.a_disk_failed(T0 - 1, T0);
        f.rules.a_disk_failed(T0 + 5_000_000, T0);
        let mut told = Vec::new();
        for after_s in [5000, 5130] {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            f.rules.a_disk_failed(T0 + 5_000_000, T0);
            told.extend(f.rules.troubles(now, &f.config, &recorder, &[], None, text));
        }
        assert_eq!(told.len(), 1);
    }

    #[test]
    fn a_detection_that_ends_again_and_again_is_told_once() {
        let mut f = Fixture::new("troubles = true", false);
        // Every 20 seconds it starts, looks well for 15 and then gives up.
        let mut told = Vec::new();
        let mut look = |after_s: i64, runs: bool, detect: bool| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let camera = CameraStatus {
                state: State::Recording,
                ..Default::default()
            };
            let analyzer = AnalyzerStatus {
                started_ms: if runs { T0 } else { now - now % 20_000 },
                heartbeat_ms: now,
                error: (!runs && after_s % 20 >= 15).then(|| "the card is full".into()),
                ..Default::default()
            };
            let mut config = f.config.clone();
            if !detect {
                config.cameras = [config::Camera {
                    detect: None,
                    ..config.cameras[0].clone()
                }]
                .into();
            }
            // Its pictures arrive only from time to time.
            let state = if runs {
                DetectState::Waiting
            } else {
                DetectState::Running
            };
            let gate = DetectStatus {
                state,
                ..Default::default()
            };
            let detection = (analyzer, BTreeMap::from([("gate".to_owned(), gate)]));
            let cameras = [("gate".to_owned(), camera)];
            let found =
                (f.rules).troubles(now, &config, &recorder, &cameras, Some(&detection), None);
            told.extend(found.into_iter().map(|m| m.title));
        };
        for s in (0..3600).step_by(5) {
            look(s, false, true);
        }
        look(3600, true, true);
        look(3725, true, true);
        // Without detection there is nothing to tell, also when it is wanted again.
        look(3730, true, false);
        look(3735, true, true);
        look(3860, true, true);
        let gate = "Front gate is recorded, but nobody is noticed there";
        let all = [
            "Nobody is being noticed",
            "Detection works again",
            gate,
            gate,
        ];
        assert_eq!(told, all);
    }

    #[test]
    fn a_camera_that_comes_back_is_no_failure_of_the_detection() {
        let mut f = Fixture::new("troubles = true", false);
        let mut look = |after_s: i64, state, seen| {
            let now = T0 + after_s * 1000;
            let recorder = RecorderStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let camera = CameraStatus {
                state,
                ..Default::default()
            };
            let analyzer = AnalyzerStatus {
                heartbeat_ms: now,
                ..Default::default()
            };
            let gate = DetectStatus {
                state: seen,
                ..Default::default()
            };
            let detection = (analyzer, BTreeMap::from([("gate".to_owned(), gate)]));
            let cameras = [("gate".to_owned(), camera)];
            let told =
                (f.rules).troubles(now, &f.config, &recorder, &cameras, Some(&detection), None);
            told.into_iter().map(|m| m.title).collect::<Vec<_>>()
        };
        use DetectState::Waiting;
        // The small stream ends first, and comes back last.
        assert_eq!(look(0, State::Recording, Waiting), Vec::<String>::new());
        look(5, State::Waiting, Waiting);
        look(130, State::Waiting, Waiting);
        let told = look(300, State::Recording, Waiting);
        assert_eq!(told, ["Front gate is recorded again"]);
    }

    #[test]
    fn one_visit_is_one_message() {
        let mut f = Fixture::new("pause_s = 60", false);
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 1000).len(), 1);
        put(&mut f.db, event(2, T0 + 20_000));
        assert_eq!(f.look(T0 + 21_000).len(), 0);
        put(&mut f.db, event(3, T0 + 90_000));
        assert_eq!(f.look(T0 + 91_000).len(), 1);
    }

    #[test]
    fn at_home_and_away_different_messages_are_wanted() {
        let mut f = Fixture::new("when = \"away\"\npause_s = 0", false);
        put(&mut f.db, event(1, T0 + 500));
        assert_eq!(f.look(T0 + 1000), []);
        f.mode.away = true;
        f.mode.since_ms = T0 + 2000;
        assert_eq!(f.look(T0 + 2000), [], "nothing about the past");
        // Who leaves is still seen when the switch is pressed.
        put(&mut f.db, event(2, T0 + 1900));
        assert_eq!(f.look(T0 + 2100), []);
        put(&mut f.db, event(3, T0 + 3000));
        assert_eq!(f.look(T0 + 3500).len(), 1);

        f.config = config("when = \"home\"\npause_s = 0", false);
        assert_eq!(f.look(T0 + 4000), []);
        put(&mut f.db, event(4, T0 + 4500));
        assert_eq!(f.look(T0 + 5000), []);
        f.mode.away = false;
        put(&mut f.db, event(5, T0 + 5500));
        assert_eq!(f.look(T0 + 6000).len(), 1);
    }

    #[test]
    fn a_pause_silences_events_but_no_failures() {
        let mut f = Fixture::new("troubles = true\npause_s = 0", false);
        f.mode.quiet_until_ms = T0 + 10_000;
        put(&mut f.db, event(1, T0 + 500));
        assert_eq!(f.look(T0 + 1000), []);
        let old = RecorderStatus::default();
        let mut look = |now| f.rules.troubles(now, &f.config, &old, &[], None, None);
        assert_eq!(look(T0 + 1000), []);
        assert_eq!(look(T0 + 122_000).len(), 1);
        // What was seen meanwhile is not told later.
        assert_eq!(f.look(T0 + 10_000), []);
        put(&mut f.db, event(2, T0 + 10_500));
        assert_eq!(f.look(T0 + 11_000).len(), 1);
        // The clock was years ahead when somebody pressed it.
        f.mode.quiet_until_ms = T0 + 1000 * crate::LONGEST_PAUSE_MS;
        assert!(!f.mode.is_quiet(T0));
    }

    #[test]
    fn outside_of_the_hours_only_troubles_are_told() {
        let hours = "from = \"08:00\"\nto = \"20:00\"\ntroubles = true";
        let mut f = Fixture::new(hours, false);
        put(&mut f.db, event(1, T0));
        assert_eq!(f.look(T0 + 1000), []);

        let working = |heartbeat_ms| RecorderStatus {
            heartbeat_ms,
            ..Default::default()
        };
        let camera = |state| {
            let error = (state != State::Recording).then(|| "no route to host".to_owned());
            let status = CameraStatus {
                state,
                error,
                ..Default::default()
            };
            [("gate".to_owned(), status)]
        };
        let mut look = |after: i64, state| {
            let now = T0 + after * 1000;
            f.rules
                .troubles(now, &f.config, &working(now), &camera(state), None, None)
        };
        assert_eq!(look(0, State::Recording), []);
        assert_eq!(look(10, State::Waiting), []);
        // A short outage is nothing.
        assert_eq!(look(60, State::Recording), []);
        assert_eq!(look(70, State::Waiting), []);
        let told = look(190, State::Connecting);
        assert_eq!(told[0].title, "Front gate is not being recorded");
        assert_eq!(told[0].text, "no route to host");
        assert_eq!(told[0].urgent, Urgent::Yes);
        assert_eq!(look(200, State::Waiting), []);
        assert_eq!(
            look(210, State::Recording)[0].title,
            "Front gate is recorded again"
        );
        assert_eq!(look(220, State::Recording), []);
    }

    #[test]
    fn a_dead_recorder_is_one_trouble_and_not_one_for_each_camera() {
        let mut f = Fixture::new("troubles = true", false);
        let old = RecorderStatus {
            heartbeat_ms: T0,
            ..Default::default()
        };
        let cameras = [("gate".to_owned(), CameraStatus::default())];
        let mut look = |now| f.rules.troubles(now, &f.config, &old, &cameras, None, None);
        assert_eq!(look(T0 + 61_000), []);
        let told = look(T0 + 200_000);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].title, "Nothing is being recorded");
        assert_eq!(told[0].link.as_deref(), Some("http://nvr:8080/#system"));
        assert_eq!(config("", false).notify[0].format, config::Format::Ntfy);
    }

    #[test]
    fn a_rule_is_tried_on_what_has_happened() {
        let seen = |start_ms: i64, camera: &str, confirmed: bool| Event {
            camera: camera.into(),
            start_ms,
            description: Some(Description {
                text: String::new(),
                confirmed,
            }),
            ..event(1, start_ms)
        };
        let events = [
            seen(T0, "gate", true),
            seen(T0 + 30_000, "gate", true),
            seen(T0 + 30_000, "yard", true),
            seen(T0 + 70_000, "gate", false),
            seen(T0 + 80_000, "gate", true),
        ];
        let count = |rule: &str, check: bool| {
            let config = config(rule, false);
            rehearse(&config.notify[0], &events, &config.cameras, check).len()
        };
        assert_eq!(count("", true), 3, "one each minute, without doubts");
        assert_eq!(count("cameras = [\"yard\"]", true), 1);
        assert_eq!(count("groups = [\"Inside\"]", true), 2, "the gate");
        assert_eq!(count("groups = [\"Gone\"]", true), 0, "not all of them");
        assert_eq!(count("pause_s = 0\nchecked = false", true), 5);
        assert_eq!(count("pause_s = 0", false), 5, "nobody has checked");
        assert_eq!(count("objects = [\"car\"]", true), 0);
    }

    #[test]
    fn who_comes_after_a_doubt_is_told() {
        let state = |end_ms| Event {
            end_ms,
            ..event(1, T0)
        };
        let doubted = || {
            let mut f = Fixture::new("pause_s = 0", true);
            put(&mut f.db, state(Some(T0 + 1000)));
            f.describe(1, "An empty yard.", false, None);
            assert_eq!(f.look(T0 + 2000), []);
            // Somebody comes to the same place, so the event goes on.
            put(&mut f.db, state(None));
            assert_eq!(f.look(T0 + 10_000), []);
            f
        };
        let mut f = doubted();
        put(&mut f.db, state(Some(T0 + 20_000)));
        assert_eq!(f.look(T0 + 21_000), [], "the model has not seen it yet");
        f.describe(1, "A man with a ladder.", true, None);
        let told = f.look(T0 + 25_000);
        assert_eq!(told.len(), 1);
        assert!(told[0].text.starts_with("A man with a ladder."));
        assert_eq!(f.look(T0 + 26_000), []);
        // Who stays is told without the model, as always.
        let mut f = doubted();
        assert_eq!(f.look(T0 + 69_000), []);
        assert_eq!(f.look(T0 + 70_000).len(), 1);
        assert_eq!(f.look(T0 + 71_000), []);
    }

    #[test]
    fn a_recorder_that_died_has_not_solved_its_problem() {
        let mut f = Fixture::new("troubles = true", false);
        let mut look = |now_s: i64, alive_s: i64, error: Option<&str>| {
            let recorder = RecorderStatus {
                heartbeat_ms: T0 + alive_s * 1000,
                error: error.map(str::to_owned),
                ..Default::default()
            };
            let told = f
                .rules
                .troubles(T0 + now_s * 1000, &f.config, &recorder, &[], None, None);
            told.into_iter().map(|m| m.title).collect::<Vec<_>>()
        };
        let broken = Some("cannot free space");
        assert_eq!(look(0, 0, broken), [""; 0]);
        assert_eq!(look(130, 130, broken), ["The recorder has a problem"]);
        assert_eq!(look(230, 130, broken), [""; 0]);
        assert_eq!(look(360, 130, broken), ["Nothing is being recorded"]);
        let both = [
            "Recording works again",
            "The recorder has no problem any more",
        ];
        assert_eq!(look(370, 370, None), both);
    }

    fn ring(text: &str, at_ms: i64) -> Bookmark {
        Bookmark {
            id: 7,
            camera: "gate".into(),
            start_ms: at_ms,
            end_ms: at_ms,
            text: text.into(),
            source: Some("Front door".into()),
        }
    }

    impl Fixture {
        fn ring(&mut self, now_ms: i64, mark: Bookmark) -> Vec<Message> {
            let (config, mode) = (&self.config, &self.mode);
            let (follower, marks) = (&self.follower, [mark]);
            self.rules.marked(now_ms, config, mode, follower, &marks)
        }
    }

    #[test]
    fn a_bell_tells_who_is_at_the_door() {
        let mut f = Fixture::new("events = false\nbookmarks = true", false);
        let mut car = event(1, T0);
        car.object = Object::Car;
        car.last_ms = T0 + 5000;
        put(&mut f.db, car);
        put(&mut f.db, event(2, T0));
        assert_eq!(f.look(T0 + 1000), []);
        let told = f.ring(T0 + 3000, ring("Doorbell", T0 + 3000));
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].title, "Doorbell at Front gate");
        assert_eq!(
            told[0].text,
            "At 21:30, reported by Front door. Seen there: Person."
        );
        assert_eq!(told[0].event, Some(2));
        let link = format!("http://nvr:8080/#camera/gate/{}", T0 + 3000);
        assert_eq!(told[0].link.as_deref(), Some(link.as_str()));
        assert_eq!(told[0].json()["bookmark"]["text"], "Doorbell");
        // Long after that nobody is seen there any more.
        let later = T0 + 70_000;
        let told = f.ring(later, ring("Doorbell", later));
        assert_eq!((told.len(), told[0].event), (1, None));
        assert!(!told[0].text.contains("Seen"), "{}", told[0].text);
        assert_eq!(told[0].scene, Some(("gate".into(), later)));
    }

    #[test]
    fn a_bell_is_heard_only_where_and_when_it_is_wanted() {
        let mut f = Fixture::new("bookmarks = true\ncameras = [\"gate\"]", false);
        assert_eq!(f.ring(T0, ring("Doorbell", T0)).len(), 1);
        // The same again within the pause, but something else is told.
        assert_eq!(f.ring(T0 + 40_000, ring("Doorbell", T0 + 40_000)), []);
        assert_eq!(f.ring(T0 + 41_000, ring("Alarm", T0 + 41_000)).len(), 1);
        assert_eq!(f.ring(T0 + 60_000, ring("Doorbell", T0 + 60_000)).len(), 1);
        // The clock was a year ahead for a moment.
        let wrong = T0 + 365 * 86_400_000;
        assert_eq!(f.ring(wrong, ring("Doorbell", wrong)).len(), 1);
        assert_eq!(
            f.ring(T0 + 120_000, ring("Doorbell", T0 + 120_000)).len(),
            1
        );
        let yard = Bookmark {
            camera: "yard".into(),
            ..ring("Doorbell", T0)
        };
        assert_eq!(f.ring(T0, yard), []);
        assert_eq!(f.ring(T0 + 900_000, ring("Late", T0)), []);
        f.mode.quiet_until_ms = T0 + 1_000_000;
        assert_eq!(f.ring(T0 + 900_000, ring("Quiet", T0 + 900_000)), []);
        for (rule, told) in [
            ("bookmarks = true\nfrom = \"22:00\"\nto = \"06:00\"", 0),
            ("bookmarks = true\nenabled = false", 0),
            ("bookmarks = true\nbookmark_texts = [\"Water\"]", 0),
            (
                "bookmarks = true\nbookmark_texts = [\"Water\", \" bell\"]",
                1,
            ),
            ("bookmark_texts = [\"Bell\"]", 0),
            ("", 0),
        ] {
            let mut f = Fixture::new(rule, false);
            assert_eq!(f.ring(T0, ring("Bell", T0)).len(), told, "{rule}");
        }
    }
}
