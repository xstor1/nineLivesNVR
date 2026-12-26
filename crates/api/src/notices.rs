//! Watches what the other processes have stored and tells about it.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::{Extension, Json};
use config::General;
use events::{Bookmark, Events, People};
use notify::{Follower, Link, Message, Mode, News, Present, Rules, Sender};
use serde_json::{Value, json};

use crate::log::Told;
use crate::settings::{Patch, Refusal, change_general, internal, refuse};
use crate::{HEARTBEAT_MS, Shared, now_ms};

const LOOK: Duration = Duration::from_secs(1);
/// Cameras need not be asked about as often.
const STATUS_EVERY: u32 = 5;
/// The longer side of a picture for a phone, in pixels.
const SENT: u16 = 1024;
/// Marked moments that wait until somebody looks.
const MOST_MARKS: usize = 50;

#[derive(Default)]
pub struct Notices {
    pub(crate) sender: Sender,
    /// `None` without a broker, else why there is no connection.
    mqtt: Mutex<Option<Option<String>>>,
    alive: Mutex<Alive>,
    /// What other programs have marked since the last look.
    marks: Mutex<Vec<Bookmark>>,
}

/// What became of the last sign of life for a service outside.
#[derive(Default)]
struct Alive {
    sent_ms: Option<i64>,
    error: Option<String>,
}

impl Notices {
    /// Another program has marked a moment.
    pub fn marked(&self, mark: Bookmark) {
        let mut marks = self.marks.lock().unwrap_or_else(PoisonError::into_inner);
        if marks.len() < MOST_MARKS {
            marks.push(mark);
        }
    }

    pub(crate) fn new_marks(&self) -> Vec<Bookmark> {
        std::mem::take(&mut *self.marks.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// For the page of settings.
    pub fn state(&self) -> Value {
        let mqtt = self.mqtt.lock().unwrap_or_else(PoisonError::into_inner);
        let mqtt = mqtt
            .as_ref()
            .map(|e| json!({ "connected": e.is_none(), "error": e }));
        let alive = self.alive.lock().unwrap_or_else(PoisonError::into_inner);
        let alive = json!({ "time_ms": alive.sent_ms, "error": alive.error });
        json!({ "sent": self.sender.fates(), "mqtt": mqtt, "alive": alive })
    }
}

/// What one look at the events has found.
#[derive(Default)]
struct Found {
    news: Vec<News>,
    messages: Vec<Message>,
    pictures: HashMap<i64, Vec<u8>>,
    present: Present,
}

pub async fn run(app: Shared) {
    let memory = Arc::new(Mutex::new((Follower::default(), Rules::default())));
    let mut link: Option<Link> = None;
    let mut cameras = Vec::new();
    let mut seen = BTreeMap::new();
    let mut every = tokio::time::interval(LOOK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut turn = 0_u32;
    let begun_ms = now_ms();
    loop {
        every.tick().await;
        turn = turn.wrapping_add(1);
        let config = app.config();
        app.notices.sender.keep(&config.notify);
        match &config.mqtt {
            Some(settings) if link.as_ref().is_some_and(|l| l.is_for(settings)) => {}
            settings => {
                // The old connection ends before the new one begins.
                drop(link.take());
                let data = &config.storage.data;
                link = settings.as_ref().and_then(|s| Link::open(s, data));
            }
        }
        let state = link.as_ref().map(Link::error);
        *(app.notices.mqtt.lock()).unwrap_or_else(PoisonError::into_inner) = state;
        let marks = app.notices.new_marks();
        if link.is_none() && !config.notify.iter().any(|r| r.enabled) {
            // Whoever switches it on later does not want to hear about the past.
            *memory.lock().unwrap_or_else(PoisonError::into_inner) = Default::default();
            continue;
        }

        if turn % STATUS_EVERY == 1 {
            let names: Vec<_> = config.cameras.iter().map(|c| c.name.clone()).collect();
            let status = app.index.query(move |index| {
                let cameras: Vec<_> = names
                    .iter()
                    .map(|n| Ok((n.clone(), index.camera_status(n)?.unwrap_or_default())))
                    .collect::<index::Result<_>>()?;
                Ok((index.recorder_status()?.unwrap_or_default(), cameras))
            });
            // Without an index nothing is being recorded, which is a trouble as well.
            let (recorder, status) = status.await.unwrap_or_else(|_| {
                let unknown = config.cameras.iter();
                let unknown = unknown.map(|c| (c.name.clone(), index::CameraStatus::default()));
                (index::RecorderStatus::default(), unknown.collect())
            });
            let detection = detection(&app, &config).await;
            let failing = crate::system::failing(&app);
            let told = {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some((at_ms, _)) = &failing {
                    memory.1.a_disk_failed(*at_ms, begun_ms);
                }
                memory.1.copies_fail(app.copies.trouble(now_ms()));
                memory.1.troubles(
                    now_ms(),
                    &config,
                    &recorder,
                    &status,
                    detection.as_ref(),
                    failing.as_ref().map(|f| f.1.as_str()),
                )
            };
            tell_with_pictures(&app, told, PICTURES_WITHIN).await;
            cameras = status;
            seen = detection.map(|d| d.1).unwrap_or_default();
        }

        let mode = app.mode.now();
        // Before the events: if those cannot be read, a bell still rings.
        if !marks.is_empty() {
            if let Some(link) = &link {
                link.marked(&config, &marks);
            }
            let told = {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                let (follower, rules) = &mut *memory;
                rules.marked(now_ms(), &config, &mode, follower, &marks)
            };
            tell_with_pictures(&app, told, PICTURES_WITHIN).await;
        }
        let mut found = Found::default();
        if config.detect.enabled && config.storage.events_db().exists() {
            let (memory, config) = (memory.clone(), config.clone());
            let look = move |db: &Events| {
                let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                let (follower, rules) = &mut *memory;
                look(db, &config, &mode, follower, rules)
            };
            match app.events.query(look).await {
                Ok(new) => found = new,
                Err(_) => {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            }
        }
        for message in found.messages {
            app.notices.sender.queue(message, now_ms);
        }
        if let Some(link) = &mut link {
            link.publish(
                &config,
                &mode,
                &found.present,
                (&cameras, &seen),
                &found.news,
                &found.pictures,
            );
        }
    }
}

/// All pictures together may take so long. Whoever waits for a message waits for all of
/// them.
const PICTURES_WITHIN: Duration = Duration::from_secs(5);

/// The picture is of whoever was seen at that moment, or else of the whole place. Without
/// one it is still worth telling.
pub async fn tell_with_pictures(app: &Shared, messages: Vec<Message>, within: Duration) {
    let until = tokio::time::Instant::now() + within;
    // Several people may hear about the same moment.
    let mut scenes = HashMap::new();
    for mut message in messages {
        if message.rule.picture {
            let add = add_picture(app, &mut message, &mut scenes);
            let _ = tokio::time::timeout_at(until, add).await;
        }
        app.notices.sender.queue(message, now_ms);
    }
}

async fn add_picture(
    app: &Shared,
    message: &mut Message,
    scenes: &mut HashMap<(String, i64), Option<Vec<u8>>>,
) {
    if let Some(event) = message.event {
        let picture = app.events.query(move |db| db.thumbnail(event)).await;
        message.picture = picture.ok().flatten();
    }
    let Some((camera, ms)) = message.scene.clone().filter(|_| message.picture.is_none()) else {
        return;
    };
    let scene = match scenes.entry((camera.clone(), ms)) {
        Entry::Occupied(known) => known.into_mut(),
        Entry::Vacant(place) => {
            let taken = crate::picture::take(app, &camera, Some(ms), Some(SENT)).await;
            place.insert(taken.ok().flatten())
        }
    };
    message.picture.clone_from(scene);
}

/// How the detection is doing. Where it has never run, nobody misses it.
pub async fn detection(app: &Shared, config: &config::Config) -> Option<notify::Detection> {
    if !config.detect.enabled || !config.storage.events_db().exists() {
        return None;
    }
    // If nobody can read it, nobody can be told about events either.
    Some(app.events.query(|db| db.status()).await.unwrap_or_default())
}

const ALIVE_EVERY: Duration = Duration::from_secs(60);

/// Tells a service outside every minute that recordings are made. If the computer
/// has no power or no network, only somebody else can tell.
pub async fn stay_alive(app: Shared) {
    let mut last: Option<(config::Alive, tokio::time::Instant)> = None;
    let mut every = tokio::time::interval(Duration::from_secs(5));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let Some(alive) = app.config().alive.clone() else {
            last = None;
            *(app.notices.alive.lock()).unwrap_or_else(PoisonError::into_inner) = Alive::default();
            continue;
        };
        // Another address is tried at once, so that the page can tell about it.
        let due = |(known, at): &(_, tokio::time::Instant)| {
            *known != alive || at.elapsed() >= ALIVE_EVERY
        };
        if !last.as_ref().is_none_or(due) {
            continue;
        }
        last = Some((alive.clone(), tokio::time::Instant::now()));
        tell_alive(&app, alive).await;
    }
}

pub async fn tell_alive(app: &Shared, alive: config::Alive) {
    let result = match why_not_well(app).await {
        Some(reason) => Err(reason),
        None => {
            let sender = app.notices.sender.clone();
            tokio::task::spawn_blocking(move || sender.alive(&alive.url))
                .await
                .unwrap_or_else(|_| Err("it could not be sent".into()))
        }
    };
    let mut state = (app.notices.alive.lock()).unwrap_or_else(PoisonError::into_inner);
    if result.is_ok() {
        state.sent_ms = Some(now_ms());
    }
    state.error = result.err();
}

/// Why nobody should be told that all is well. One camera of many is no reason:
/// about that this computer can tell itself.
async fn why_not_well(app: &Shared) -> Option<String> {
    let names: Vec<_> = app
        .config()
        .cameras
        .iter()
        .map(|c| c.name.clone())
        .collect();
    let state = app.index.query(move |index| {
        let mut recorded = names.is_empty();
        for name in &names {
            let status = index.camera_status(name)?.unwrap_or_default();
            recorded |= status.state == index::State::Recording;
        }
        Ok((index.recorder_status()?.unwrap_or_default(), recorded))
    });
    let (recorder, recorded) = state.await.unwrap_or_default();
    if now_ms() - recorder.heartbeat_ms >= HEARTBEAT_MS {
        return Some("not sent, because the recorder does not run".into());
    }
    if recorder.error.is_some() {
        return Some("not sent, because the recorder has a problem".into());
    }
    (!recorded).then(|| "not sent, because no camera is being recorded".into())
}

fn look(
    db: &Events,
    config: &config::Config,
    mode: &Mode,
    follower: &mut Follower,
    rules: &mut Rules,
) -> index::Result<Found> {
    let now = now_ms();
    let wanted = config.recognise.any();
    let names = config.storage.known_db();
    // Without names it is still worth telling.
    let people = (wanted && names.exists())
        .then(|| People::open_read_only(&names).ok())
        .flatten();
    let news = follower.look(now, db, people.as_ref())?;
    let mut messages = rules.events(now, config, mode, follower);
    let mut pictures = HashMap::new();
    if config.mqtt.is_some() {
        for News { event, .. } in &news {
            if let Some(picture) = db.thumbnail(event.id)? {
                pictures.insert(event.id, picture);
            }
        }
    }
    for message in messages.iter_mut().filter(|m| m.rule.picture) {
        if let Some(event) = message.event {
            message.picture = db.thumbnail(event)?;
        }
    }
    // If the analysis died, nobody ended its events.
    let running = now - db.status()?.0.heartbeat_ms < HEARTBEAT_MS;
    let present = if running {
        db.there()?.into_iter().collect()
    } else {
        Present::default()
    };
    Ok(Found {
        news,
        messages,
        pictures,
        present,
    })
}

pub async fn create(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    headers: HeaderMap,
    Json(patch): Json<Patch>,
) -> Result<Json<Value>, Refusal> {
    told.about(
        patch
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let add = |g: &mut General| Ok(g.set_message(None, patch)?);
    change_general(&app, &headers, "messages were set up", add).await
}

pub async fn edit(
    State(app): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
    Json(patch): Json<Patch>,
) -> Result<Json<Value>, Refusal> {
    let edit = move |g: &mut General| Ok(g.set_message(Some(&name), patch)?);
    change_general(&app, &headers, "messages were changed", edit).await
}

pub async fn remove(
    State(app): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, Refusal> {
    let remove = move |g: &mut General| Ok(g.remove_message(&name)?);
    change_general(&app, &headers, "messages were removed", remove).await
}

/// So many days are tried, and no more events than this.
const REHEARSED_MS: i64 = 7 * 86_400_000;
const MOST_REHEARSED: u32 = 20_000;
const SHOWN: usize = 8;

/// What a rule would have sent in the last days, before anybody saves it.
pub async fn rehearse(
    State(app): State<Shared>,
    Json(mut patch): Json<Patch>,
) -> Result<Json<Value>, Refusal> {
    // Nothing is sent anywhere.
    patch.insert("name".into(), "rehearsal".into());
    patch.insert("url".into(), "http://127.0.0.1/".into());
    let rule: config::Notify =
        serde_json::from_value(Value::Object(patch)).map_err(|_| refuse("this is no message"))?;
    let problems = rule.problems();
    if !problems.is_empty() {
        return Err(Refusal(axum::http::StatusCode::BAD_REQUEST, problems));
    }
    let config = app.config();
    let second_check = config.describe.is_some();
    let nothing = || json!({ "count": 0, "since_ms": null, "cameras": [], "latest": [] });
    if !config.storage.events_db().exists() {
        return Ok(Json(nothing()));
    }
    let look = move |db: &Events| {
        let mut events = db.list(&events::Filter {
            from_ms: Some(now_ms() - REHEARSED_MS),
            // Nothing stands for all, also if a group has no camera. The rule leaves those out.
            cameras: (rule.chosen(&config.cameras).into_iter())
                .map(str::to_owned)
                .collect(),
            objects: rule.objects.clone(),
            limit: MOST_REHEARSED,
            ..Default::default()
        })?;
        // With more events than that, only the time they cover counts.
        let whole = events.len() < MOST_REHEARSED as usize;
        let first = db.first_ms()?.unwrap_or_else(now_ms);
        let since = match events.last() {
            Some(oldest) if !whole => oldest.start_ms,
            _ => first.max(now_ms() - REHEARSED_MS),
        };
        events.reverse();
        let told = notify::rehearse(&rule, &events, &config.cameras, second_check);
        let mut cameras: BTreeMap<&str, usize> = BTreeMap::new();
        for event in &told {
            *cameras.entry(&event.camera).or_default() += 1;
        }
        let mut cameras: Vec<_> = cameras.into_iter().collect();
        cameras.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let latest: Vec<_> = told.iter().rev().take(SHOWN).collect();
        Ok(json!({ "count": told.len(), "since_ms": since, "cameras": cameras, "latest": latest }))
    };
    app.search
        .query(look)
        .await
        .map(Json)
        .map_err(|_| internal())
}

/// Sends a message to see whether it arrives.
pub async fn attempt(
    State(app): State<Shared>,
    Path(name): Path<String>,
) -> Result<Json<Value>, Refusal> {
    let config = app.config();
    let rule = config.notify.iter().find(|r| r.name == name);
    let message =
        notify::trial(rule.ok_or_else(|| refuse("this message does not exist any more"))?);
    let sender = app.notices.sender.clone();
    let sent = tokio::task::spawn_blocking(move || sender.attempt(&message, now_ms)).await;
    sent.map_err(|_| internal())?.map_err(|e| refuse(&e))?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use events::{Area, Change, Event, FaceSeen, Look, Recognised};

    use super::*;

    #[test]
    fn events_are_told_even_if_nobody_knows_the_names() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "[storage]\nrecordings='/r'\ndata='{}'\n[recognise]\nfaces=true\n\
             [[camera]]\nname='gate'\nmain='rtsp://h/1'\nsub='rtsp://h/2'\n\
             [[notify]]\nname='phone'\nurl='https://ntfy.sh/x'\nchecked=false",
            dir.path().display()
        );
        let config = config::Config::parse(&text, |_| None).unwrap();
        let mut db = Events::open(&config.storage.events_db()).unwrap();
        std::fs::write(config.storage.known_db(), vec![0x55; 8192]).unwrap();
        let (mut follower, mut rules) = (Follower::default(), Rules::default());
        let mode = Mode::default();
        look(&db, &config, &mode, &mut follower, &mut rules).unwrap();

        let now = now_ms();
        let event = Event {
            id: 1,
            camera: "gate".into(),
            object: config::Object::Person,
            start_ms: now,
            last_ms: now,
            end_ms: None,
            score: 0.8,
            best_ms: now,
            area: Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: Recognised::default(),
        };
        db.apply(&[Change::Event(event)]).unwrap();
        let face = FaceSeen {
            time_ms: now,
            jpeg: vec![1],
            vector: vec![1.0, 0.0],
            quality: 0.9,
            person: Some(1),
            likeness: 0.9,
        };
        let seen = Look {
            face: Some(face),
            ..Look::default()
        };
        db.looked(1, None, &seen).unwrap();
        let found = look(&db, &config, &mode, &mut follower, &mut rules).unwrap();
        assert_eq!((found.news.len(), found.messages.len()), (1, 1));
        assert!(found.news[0].event.recognised.face);
    }
}
