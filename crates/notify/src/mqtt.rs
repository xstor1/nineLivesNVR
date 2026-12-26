//! Publishes what happens over MQTT, for Home Assistant and other programs.
//!
//! | topic below `[mqtt] topic` | |
//! |---|---|
//! | `status` | `online` or `offline`, also after a crash |
//! | `mode` | `home` or `away`, as switched on the page |
//! | `events` | JSON for each event that began, ended, goes on, was described or recognised |
//! | `bookmarks` | JSON for each moment that a camera or another program has marked |
//! | `CAMERA/doorbell` | JSON whenever the bell of the camera rings |
//! | `CAMERA/noticed` | JSON whenever the camera itself notices something else |
//! | `CAMERA/recording` | `ON` or `OFF` |
//! | `CAMERA/unusual` | `ON` if it may be covered or turned, otherwise `OFF` |
//! | `CAMERA/OBJECT` | how many are there now |
//! | `CAMERA/zones/ZONE` | JSON: how many of each kind are in it now |
//! | `CAMERA/picture` | JPEG of the last event |
//! | `CAMERA/last` | JSON: what the last event was, in words |

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use config::{Config, Mqtt, OWN_EVENT_SOURCE, Object, OwnEvent};
use events::{Bookmark, DetectState, DetectStatus, There};
use index::{CameraStatus, State};
use rumqttc::{AsyncClient, ConnectionError, Event, LastWill, MqttOptions, Packet, QoS, Transport};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::follow::{News, What};
use crate::mode::Mode;
use crate::title;

/// Messages that wait for the broker. More are dropped. After a connection everything is
/// sent at once: with 16 cameras of three zones that are about 800.
const WAITING: usize = 4000;
/// Topics have a limit, and nobody can read such a name anyway.
const LONGEST_ZONE: usize = 200;
const AGAIN: Duration = Duration::from_secs(10);
/// Among the data: what a broker keeps from us. It is remembered here and not asked
/// from the broker, because there could be another installation with the same topic.
const FILE: &str = "mqtt.json";

/// How many objects are there now.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Present {
    cameras: BTreeMap<(String, Object), usize>,
    /// By camera and zone.
    zones: BTreeMap<(String, String, Object), usize>,
}

impl FromIterator<There> for Present {
    fn from_iter<T: IntoIterator<Item = There>>(all: T) -> Self {
        let mut present = Self::default();
        for there in all {
            for zone in there.zones {
                let place = (there.camera.clone(), zone, there.object);
                *present.zones.entry(place).or_default() += 1;
            }
            let place = (there.camera, there.object);
            *present.cameras.entry(place).or_default() += 1;
        }
        present
    }
}

/// What the analysis says about each camera.
type Seen = BTreeMap<String, DetectStatus>;
type Topics = BTreeMap<String, Vec<u8>>;
type Last = HashMap<String, (i64, i64)>;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Remembered {
    server: String,
    topics: BTreeSet<String>,
}

impl Remembered {
    /// What was sent to another broker is of no use.
    fn load(file: &Path, server: &str) -> Self {
        let text = fs::read(file).unwrap_or_default();
        let found: Self = serde_json::from_slice(&text).unwrap_or_default();
        if found.server == server {
            found
        } else {
            Self {
                server: server.into(),
                ..Self::default()
            }
        }
    }

    fn save(&self, file: &Path) -> std::io::Result<()> {
        let new = file.with_extension("json.new");
        fs::write(&new, serde_json::to_vec(self)?)?;
        fs::rename(new, file)
    }
}

/// The connection to one broker. Ends when it is dropped.
pub struct Link {
    settings: Mqtt,
    client: AsyncClient,
    task: tokio::task::JoinHandle<()>,
    /// Counts connections. After each one everything is published again.
    connections: Arc<AtomicU64>,
    error: Arc<Mutex<Option<String>>>,
    seen: u64,
    /// What the broker keeps for those who come later. The content is empty if it is
    /// not known.
    kept: HashMap<String, Vec<u8>>,
    remembered: Remembered,
    file: PathBuf,
    /// The last event of each camera, by its beginning.
    last: Last,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn explain(error: &ConnectionError) -> String {
    match error {
        ConnectionError::ConnectionRefused(code) => {
            format!("the broker refuses the connection: {code:?}")
        }
        ConnectionError::NetworkTimeout | ConnectionError::FlushTimeout => {
            "the broker does not answer".into()
        }
        ConnectionError::Io(e) => format!("the broker cannot be reached: {}", e.kind()),
        ConnectionError::Tls(e) => crate::tls::explain(e),
        _ => "the connection to the broker broke".into(),
    }
}

impl Link {
    /// Has to run inside of the runtime. `None` if the settings are of no use.
    pub fn open(settings: &Mqtt, data: &Path) -> Option<Self> {
        let (host, port) = settings.host_and_port()?;
        // Two installations on one broker must not throw each other out.
        // Numbers of processes are often the same in containers.
        let id = format!(
            "{}-{:016x}",
            config::APP_NAME,
            RandomState::new().hash_one(0)
        );
        let mut options = MqttOptions::new(id, host, port);
        options.set_keep_alive(Duration::from_secs(30));
        options.set_max_packet_size(1 << 20, 1 << 20);
        let status = format!("{}/status", settings.topic);
        options.set_last_will(LastWill::new(status, "offline", QoS::AtLeastOnce, true));
        if let Some(name) = &settings.username {
            let password = settings.password.as_ref().map_or("", |p| p.reveal());
            options.set_credentials(name, password);
        }
        if settings.encrypted {
            let client = crate::tls::client(settings.certificates()?);
            let client = client.inspect_err(|e| warn!("MQTT cannot be encrypted: {e}"));
            options.set_transport(Transport::tls_with_config(client.ok()?.into()));
        }
        let (client, mut events) = AsyncClient::new(options, WAITING);
        let connections = Arc::new(AtomicU64::new(0));
        let error = Arc::new(Mutex::new(Some("not connected yet".to_owned())));
        let (count, why) = (connections.clone(), error.clone());
        let task = tokio::spawn(async move {
            let set = |e: Option<String>| {
                let mut why = why.lock().unwrap_or_else(PoisonError::into_inner);
                let new = *why != e;
                *why = e;
                new
            };
            loop {
                match events.poll().await {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        set(None);
                        info!("connected to the MQTT broker");
                        count.fetch_add(1, Ordering::Release);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let text = explain(&e);
                        if set(Some(text.clone())) {
                            warn!("MQTT: {text}");
                        }
                        tokio::time::sleep(AGAIN).await;
                    }
                }
            }
        });
        let file = data.join(FILE);
        let remembered = Remembered::load(&file, &settings.server);
        let kept = remembered.topics.iter().cloned();
        Some(Self {
            kept: kept.map(|name| (name, Vec::new())).collect(),
            remembered,
            file,
            settings: settings.clone(),
            client,
            task,
            connections,
            error,
            seen: 0,
            last: Last::new(),
        })
    }

    pub fn is_for(&self, settings: &Mqtt) -> bool {
        self.settings == *settings
    }

    /// Why there is no connection.
    pub fn error(&self) -> Option<String> {
        let error = self.error.lock().unwrap_or_else(PoisonError::into_inner);
        error.clone()
    }

    /// Publishes what is new. `pictures` are those of the events in `news`.
    pub fn publish(
        &mut self,
        config: &Config,
        mode: &Mode,
        present: &Present,
        (cameras, seen): (&[(String, CameraStatus)], &Seen),
        news: &[News],
        pictures: &HashMap<i64, Vec<u8>>,
    ) {
        if self.error().is_some() {
            return;
        }
        let connections = self.connections.load(Ordering::Acquire);
        if connections != self.seen {
            self.seen = connections;
            self.kept.values_mut().for_each(Vec::clear);
        }
        let topic = self.settings.topic.clone();
        let mut states = states(&topic, config, present, cameras, seen);
        states.insert(format!("{topic}/mode"), mode.name().into());
        if self.settings.discovery {
            states.extend(discovery(&topic, config));
        }
        for name in gone(&topic, &self.kept, &states, config) {
            // Empty content makes a broker forget a topic, and Home Assistant a sensor.
            let sent = self
                .client
                .try_publish(&name, QoS::AtLeastOnce, true, Vec::new());
            if sent.is_err() {
                return;
            }
            self.kept.remove(&name);
        }
        for News { event, .. } in news {
            if !config.cameras.iter().any(|c| c.name == event.camera)
                || !is_last(&mut self.last, event)
            {
                continue;
            }
            let base = format!("{topic}/{}", event.camera);
            let picture = pictures.get(&event.id);
            states.insert(format!("{base}/last"), summary(event, picture.is_some()));
            if let Some(picture) = picture {
                states.insert(format!("{base}/picture"), picture.clone());
            }
        }
        for (name, content) in states {
            if self.kept.get(&name) == Some(&content) {
                continue;
            }
            let sent = self
                .client
                .try_publish(&name, QoS::AtLeastOnce, true, content.clone());
            if sent.is_err() {
                // It is still different the next time.
                break;
            }
            self.kept.insert(name, content);
        }
        self.remember();
        for news in news {
            let text = told(config, news).to_string();
            let name = format!("{topic}/events");
            if self
                .client
                .try_publish(name, QoS::AtLeastOnce, false, text)
                .is_err()
            {
                warn!("too many MQTT messages wait, one is dropped");
            }
        }
    }
}

impl Link {
    /// Tells about moments that a camera or another program has marked just now. They are
    /// not kept: whoever comes later must not think that the bell rings.
    pub fn marked(&self, config: &Config, marks: &[Bookmark]) {
        if self.error().is_some() {
            return;
        }
        let told = marks
            .iter()
            .flat_map(|m| rung(&self.settings.topic, config, m));
        for (name, content) in told {
            let content = content.to_string();
            let sent = self
                .client
                .try_publish(name, QoS::AtLeastOnce, false, content);
            if sent.is_err() {
                warn!("too many MQTT messages wait, one is dropped");
            }
        }
    }

    fn remember(&mut self) {
        let same = self.kept.len() == self.remembered.topics.len()
            && self.kept.keys().all(|k| self.remembered.topics.contains(k));
        if same {
            return;
        }
        self.remembered.topics = self.kept.keys().cloned().collect();
        if let Err(e) = self.remembered.save(&self.file) {
            warn!("cannot write {}: {e}", self.file.display());
        }
    }
}

/// Whether no later event of this camera was seen. An earlier one can still be
/// described or recognised.
fn is_last(last: &mut Last, event: &events::Event) -> bool {
    let this = (event.start_ms, event.id);
    let last = last.entry(event.camera.clone()).or_insert(this);
    *last = this.max(*last);
    *last == this
}

/// `picture`: whether that of the camera is of this event.
fn summary(event: &events::Event, picture: bool) -> Vec<u8> {
    let said = event.description.as_ref().filter(|d| d.confirmed);
    let text = said.map_or_else(|| title(event.object), |d| d.text.clone());
    json!({
        "text": text,
        "event_id": event.id,
        "picture": picture,
        "object": event.object,
        "start_ms": event.start_ms,
        "zones": event.zones,
        "person": event.recognised.name,
        "plate": event.recognised.plate,
        "kmh": event.speed.as_ref().map(|s| s.kmh),
    })
    .to_string()
    .into()
}

/// What the broker still keeps of cameras and objects that are not there any more.
fn gone(
    topic: &str,
    kept: &HashMap<String, Vec<u8>>,
    states: &Topics,
    config: &Config,
) -> Vec<String> {
    // These are only sent when something happens.
    let stays = |name: &str| {
        config.cameras.iter().any(|c| {
            let of = name.strip_prefix(&format!("{topic}/{}/", c.name));
            match of {
                Some("unusual") => c.watches_view(),
                of => matches!(of, Some("picture" | "last" | "recording")),
            }
        })
    };
    let names = kept.keys();
    let gone = names.filter(|name| !states.contains_key(*name) && !stays(name));
    let mut gone: Vec<_> = gone.cloned().collect();
    // Sensors before their values, or Home Assistant complains about empty ones.
    gone.sort_by_key(|name| name.starts_with(&format!("{topic}/")));
    gone
}

fn told(config: &Config, news: &News) -> Value {
    let event = &news.event;
    let camera = config.cameras.iter().find(|c| c.name == event.camera);
    json!({
        "type": match news.what {
            What::Began => "new",
            What::Ended => "end",
            What::Resumed => "resumed",
            What::Entered => "entered",
            What::Changed => "changed",
            What::Described => "described",
            What::Recognised => "recognised",
        },
        "camera_title": camera.map(|c| &c.title),
        "event": event,
        "earlier": news.earlier,
    })
}

/// What is told about a marked moment: to all, and as an event of the camera if it was the
/// camera that noticed it.
fn rung(topic: &str, config: &Config, mark: &Bookmark) -> Vec<(String, Value)> {
    let Some(camera) = config.cameras.iter().find(|c| c.name == mark.camera) else {
        return Vec::new();
    };
    let all = json!({ "camera_title": camera.title, "bookmark": mark });
    let mut told = vec![(format!("{topic}/bookmarks"), all)];
    let by_camera = mark.source.as_deref() == Some(OWN_EVENT_SOURCE);
    let mut own = camera.own_events.iter().flat_map(|own| &own.wanted);
    if let Some(what) = own.find(|w| by_camera && w.text() == mark.text) {
        let (name, kind) = match what {
            OwnEvent::Doorbell => ("doorbell", json!("ring")),
            other => ("noticed", json!(other)),
        };
        let event = json!({ "event_type": kind, "start_ms": mark.start_ms });
        told.push((format!("{topic}/{}/{name}", camera.name), event));
    }
    told
}

/// Objects that are looked for on each camera.
fn looked_for(config: &Config) -> impl Iterator<Item = (&config::Camera, Object)> {
    let cameras = config.cameras.iter().filter(|_| config.detect.enabled);
    cameras.flat_map(|c| {
        let objects = c.detect.iter().flat_map(|d| d.objects.keys().copied());
        objects.map(move |o| (c, o))
    })
}

/// Every zone with the objects that are looked for on its camera.
fn watched_zones(config: &Config) -> impl Iterator<Item = (&config::Camera, &str, Vec<Object>)> {
    let cameras = config.cameras.iter().filter(|_| config.detect.enabled);
    let watched = cameras.filter_map(|c| Some((c, c.detect.as_ref()?)));
    watched.flat_map(|(c, detect)| {
        let zones = detect.zones.iter().filter(|z| z.name.len() <= LONGEST_ZONE);
        zones.map(move |z| (c, z.name.as_str(), detect.objects.keys().copied().collect()))
    })
}

/// Names of zones are free text, but some characters have a meaning in a topic.
fn zone_topic(topic: &str, camera: &config::Camera, zone: &str) -> String {
    let plain = zone.chars().map(|c| match c {
        '/' | '+' | '#' | '%' => format!("%{:02X}", c as u32),
        c if c.is_control() => format!("%{:02X}", c as u32),
        c => c.to_string(),
    });
    let plain: String = plain.collect();
    format!("{topic}/{}/zones/{plain}", camera.name)
}

/// The same for Home Assistant, which takes only letters without accents, digits, `_` and
/// `-`. Different names stay different.
fn zone_id(zone: &str) -> String {
    let plain = zone.chars().map(|c| match c {
        c if c.is_ascii_alphanumeric() => c.to_string(),
        c => format!("-{:x}-", c as u32),
    });
    plain.collect()
}

/// Cameras that somebody would notice to be covered.
fn with_views(config: &Config) -> impl Iterator<Item = &config::Camera> {
    let cameras = config.cameras.iter().filter(|_| config.detect.enabled);
    cameras.filter(|c| c.watches_view())
}

fn states(
    topic: &str,
    config: &Config,
    present: &Present,
    cameras: &[(String, CameraStatus)],
    seen: &Seen,
) -> Topics {
    let mut states = Topics::from([(format!("{topic}/status"), b"online".to_vec())]);
    for (name, status) in cameras {
        let recording = status.state == State::Recording;
        let text = if recording { "ON" } else { "OFF" };
        states.insert(format!("{topic}/{name}/recording"), text.into());
    }
    for camera in with_views(config) {
        // Without pictures nobody knows, and what was told before stays.
        let status = seen.get(&camera.name);
        let Some(status) = status.filter(|s| s.state == DetectState::Running) else {
            continue;
        };
        let text = if status.unusual_ms.is_some() {
            "ON"
        } else {
            "OFF"
        };
        states.insert(format!("{topic}/{}/unusual", camera.name), text.into());
    }
    for (camera, object) in looked_for(config) {
        let place = (camera.name.clone(), object);
        let count = present.cameras.get(&place).unwrap_or(&0);
        let name = format!("{topic}/{}/{}", camera.name, object.name());
        states.insert(name, count.to_string().into());
    }
    for (camera, zone, objects) in watched_zones(config) {
        let count = |object: &Object| {
            let place = (camera.name.clone(), zone.to_owned(), *object);
            let count = present.zones.get(&place).copied().unwrap_or(0);
            (object.name().to_owned(), json!(count))
        };
        let counts: Value = objects.iter().map(count).collect();
        states.insert(zone_topic(topic, camera, zone), counts.to_string().into());
    }
    states
}

/// What Home Assistant reads to add devices by itself.
fn discovery(topic: &str, config: &Config) -> Topics {
    let id = topic.replace('/', "_");
    let mut topics = Topics::new();
    let mut add = |kind: &str, camera: &config::Camera, what: &str, content: Value| {
        let unique = format!("{id}_{}_{what}", camera.name);
        let mut entity = json!({
            "unique_id": unique,
            "availability_topic": format!("{topic}/status"),
            "device": {
                "identifiers": [format!("{id}_{}", camera.name)],
                "name": camera.title,
                "manufacturer": config::TITLE,
            },
        });
        if let (Some(entity), Value::Object(content)) = (entity.as_object_mut(), content) {
            entity.extend(content);
        }
        let name = format!("homeassistant/{kind}/{id}/{}_{what}/config", camera.name);
        topics.insert(name, entity.to_string().into());
    };
    for camera in config.cameras.iter() {
        let base = format!("{topic}/{}", camera.name);
        let recording = json!({
            "name": "Recording",
            "device_class": "running",
            "entity_category": "diagnostic",
            "state_topic": format!("{base}/recording"),
        });
        add("binary_sensor", camera, "recording", recording);
        let own = camera.own_events.iter().flat_map(|own| &own.wanted);
        let (bell, others): (Vec<&OwnEvent>, Vec<&OwnEvent>) =
            own.partition(|w| **w == OwnEvent::Doorbell);
        if !bell.is_empty() {
            let bell = json!({
                "name": "Doorbell",
                "device_class": "doorbell",
                "event_types": ["ring"],
                "state_topic": format!("{base}/doorbell"),
            });
            add("event", camera, "doorbell", bell);
        }
        if !others.is_empty() {
            let noticed = json!({
                "name": "Noticed by the camera",
                "event_types": others,
                "state_topic": format!("{base}/noticed"),
            });
            add("event", camera, "noticed", noticed);
        }
        if camera.detect.is_some() && config.detect.enabled {
            let picture = json!({
                "name": "Last event",
                "content_type": "image/jpeg",
                "image_topic": format!("{base}/picture"),
            });
            add("image", camera, "picture", picture);
            let last = json!({
                "name": "Last event",
                "state_topic": format!("{base}/last"),
                // Home Assistant takes no longer states.
                "value_template": "{{ value_json.text[:250] }}",
                "json_attributes_topic": format!("{base}/last"),
            });
            add("sensor", camera, "last", last);
        }
    }
    for camera in with_views(config) {
        let unusual = json!({
            "name": "Covered or turned",
            "device_class": "problem",
            "entity_category": "diagnostic",
            "state_topic": format!("{topic}/{}/unusual", camera.name),
        });
        add("binary_sensor", camera, "unusual", unusual);
    }
    for (camera, object) in looked_for(config) {
        let presence = json!({
            "name": title(object),
            "device_class": "occupancy",
            "state_topic": format!("{topic}/{}/{}", camera.name, object.name()),
            "value_template": "{{ 'ON' if value | int(0) > 0 else 'OFF' }}",
        });
        add("binary_sensor", camera, object.name(), presence);
    }
    for (camera, zone, objects) in watched_zones(config) {
        for object in objects {
            let presence = json!({
                "name": format!("{} in {zone}", title(object)),
                "device_class": "occupancy",
                "state_topic": zone_topic(topic, camera, zone),
                "value_template": format!(
                    "{{{{ 'ON' if value_json.{} | int(0) > 0 else 'OFF' }}}}",
                    object.name()
                ),
                // Ten zones with ten kinds are a hundred. Who needs the others turns them on.
                "enabled_by_default": object == Object::Person,
            });
            let what = format!("zone_{}_{}", zone_id(zone), object.name());
            add("binary_sensor", camera, &what, presence);
        }
    }
    let mode = json!({
        "name": "Home or away",
        "unique_id": format!("{id}_mode"),
        "availability_topic": format!("{topic}/status"),
        "device": { "identifiers": [id], "name": config::TITLE, "manufacturer": config::TITLE },
        "device_class": "enum",
        "options": ["home", "away"],
        "state_topic": format!("{topic}/mode"),
    });
    let name = format!("homeassistant/sensor/{id}/mode/config");
    topics.insert(name, mode.to_string().into());
    topics
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use events::Events;

    use super::*;
    use crate::Follower;
    use crate::follow::tests::{T0, event, put};

    fn config(port: u16) -> Config {
        let text = format!(
            "[storage]\nrecordings = \"/r\"\ndata = \"/d\"\n[detect]\nobjects = [\"person\", \"cat\"]\n\
             [mqtt]\nserver = \"127.0.0.1:{port}\"\nusername = \"me\"\npassword = \"pw\"\n\
             [[camera]]\nname = \"gate\"\ntitle = \"Front gate\"\nmain = \"rtsp://10.0.0.1/a\"\nsub = \"rtsp://10.0.0.1/b\"\n\
             [[camera]]\nname = \"attic\"\nmain = \"rtsp://10.0.0.2/a\"\n"
        );
        Config::parse(&text, |_| None).unwrap()
    }

    #[test]
    fn home_assistant_learns_about_every_camera() {
        let topics = discovery("ninelives", &config(1883));
        let names: Vec<_> = topics.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "homeassistant/binary_sensor/ninelives/attic_recording/config",
                "homeassistant/binary_sensor/ninelives/gate_cat/config",
                "homeassistant/binary_sensor/ninelives/gate_person/config",
                "homeassistant/binary_sensor/ninelives/gate_recording/config",
                "homeassistant/binary_sensor/ninelives/gate_unusual/config",
                "homeassistant/image/ninelives/gate_picture/config",
                "homeassistant/sensor/ninelives/gate_last/config",
                "homeassistant/sensor/ninelives/mode/config",
            ]
        );
        let person: Value = serde_json::from_slice(&topics[names[2]]).unwrap();
        assert_eq!(person["state_topic"], "ninelives/gate/person");
        assert_eq!(person["device"]["name"], "Front gate");
        assert_eq!(person["unique_id"], "ninelives_gate_person");
    }

    #[test]
    fn home_assistant_learns_who_is_in_a_zone() {
        let zone = |name: &str| {
            format!("{{ name = \"{name}\", area = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]] }}")
        };
        let text = format!(
            "[storage]\nrecordings = \"/r\"\ndata = \"/d\"\n[detect]\nobjects = [\"person\", \"car\"]\n\
             [[camera]]\nname = \"gate\"\nmain = \"rtsp://10.0.0.1/a\"\nsub = \"rtsp://10.0.0.1/b\"\n\
             [camera.detect]\nzones = [{}, {}]\n",
            zone("Příjezd"),
            zone("In/out #1")
        );
        let config = Config::parse(&text, |_| None).unwrap();
        let there = |object, zones: &[&str]| There {
            camera: "gate".into(),
            object,
            zones: zones.iter().map(|&z| z.into()).collect(),
        };
        let present: Present = [
            there(Object::Person, &["Příjezd", "In/out #1"]),
            there(Object::Person, &["Příjezd"]),
            there(Object::Car, &[]),
        ]
        .into_iter()
        .collect();
        let states = states("n", &config, &present, &[], &Seen::new());
        let read = |name: &str| -> Value { serde_json::from_slice(&states[name]).unwrap() };
        assert_eq!(read("n/gate/person"), 2);
        assert_eq!(read("n/gate/car"), 1);
        assert_eq!(
            read("n/gate/zones/Příjezd"),
            json!({ "person": 2, "car": 0 })
        );
        let other = "n/gate/zones/In%2Fout %231";
        assert_eq!(read(other), json!({ "person": 1, "car": 0 }));

        let topics = discovery("n", &config);
        let sensors: Vec<_> = topics.keys().filter(|t| t.contains("_zone_")).collect();
        assert_eq!(sensors.len(), 4);
        let allowed = |c: char| c.is_ascii_alphanumeric() || "_-/".contains(c);
        assert!(
            sensors.iter().all(|t| t.chars().all(allowed)),
            "{sensors:?}"
        );
        // Each one listens to a topic that there is.
        for name in &sensors {
            let sensor: Value = serde_json::from_slice(&topics[*name]).unwrap();
            assert!(states.contains_key(sensor["state_topic"].as_str().unwrap()));
            let person = sensor["name"].as_str().unwrap().starts_with("Person in ");
            assert_eq!(sensor["enabled_by_default"], person);
        }
        assert_ne!(zone_id("a b"), zone_id("a-b"));
        let long = Config::parse(&text.replace("Příjezd", &"x".repeat(70_000)), |_| None);
        assert_eq!(watched_zones(&long.unwrap()).count(), 1);

        // A zone that was removed goes away, with its sensors first.
        let kept: HashMap<_, _> = topics.into_iter().chain(states).collect();
        let without = text.split("[camera.detect]").next().unwrap();
        let without = Config::parse(without, |_| None).unwrap();
        let mut now = super::states("n", &without, &Present::default(), &[], &Seen::new());
        now.extend(discovery("n", &without));
        let gone = gone("n", &kept, &now, &without);
        assert_eq!(gone.len(), 6);
        assert!(gone[4..].iter().all(|t| t.starts_with("n/gate/zones/")));
    }

    #[test]
    fn the_bell_of_a_camera_rings_in_home_assistant() {
        let mut config = config(1883);
        let with = "[storage]\nrecordings='/r'\ndata='/d'\n[[camera]]\nname='gate'\n\
                    main='rtsp://10.0.0.1/a'\nown_events=['doorbell','person','line']\n";
        let with = Config::parse(with, |_| None).unwrap();
        config.cameras = with.cameras.clone();
        let topics = discovery("ninelives", &config);
        let read = |what: &str| -> Value {
            let name = format!("homeassistant/event/ninelives/gate_{what}/config");
            serde_json::from_slice(&topics[&name]).unwrap()
        };
        assert_eq!(read("doorbell")["event_types"], json!(["ring"]));
        assert_eq!(read("noticed")["event_types"], json!(["person", "line"]));
        let mark = |camera: &str, text: &str, source: &str| Bookmark {
            id: 7,
            camera: camera.into(),
            start_ms: T0,
            end_ms: T0,
            text: text.into(),
            source: Some(source.into()),
        };
        let told = |mark: Bookmark| rung("ninelives", &config, &mark);
        let bell = told(mark("gate", "Doorbell", OWN_EVENT_SOURCE));
        assert_eq!(bell[0].0, "ninelives/bookmarks");
        assert_eq!(bell[0].1["bookmark"]["text"], "Doorbell");
        // Where Home Assistant was told to listen, and with a type it knows.
        assert_eq!(json!(bell[1].0), read("doorbell")["state_topic"]);
        assert_eq!(bell[1].1["event_type"], "ring");
        let line = told(mark("gate", "Line crossed", OWN_EVENT_SOURCE));
        assert_eq!(json!(line[1].0), read("noticed")["state_topic"]);
        assert_eq!(line[1].1["event_type"], "line");
        // Another program has marked it, so no camera noticed it.
        assert_eq!(told(mark("gate", "Doorbell", "Alarm")).len(), 1);
        assert!(told(mark("gone", "Doorbell", OWN_EVENT_SOURCE)).is_empty());
    }

    #[test]
    fn a_restart_of_the_analysis_does_not_uncover_a_camera() {
        let config = config(1883);
        let topic = "ninelives/gate/unusual";
        let look = |state, unusual_ms| {
            let status = DetectStatus {
                state,
                unusual_ms,
                ..Default::default()
            };
            let seen = Seen::from([("gate".to_owned(), status)]);
            states("ninelives", &config, &Present::default(), &[], &seen)
        };
        let covered = look(DetectState::Running, Some(T0));
        assert_eq!(covered[topic], b"ON");
        let kept: HashMap<_, _> = covered.into_iter().collect();
        for restarted in [
            look(DetectState::Waiting, None),
            states("ninelives", &config, &Present::default(), &[], &Seen::new()),
        ] {
            assert!(!restarted.contains_key(topic));
            assert!(!gone("ninelives", &kept, &restarted, &config).contains(&topic.to_owned()));
        }
        assert_eq!(look(DetectState::Running, None)[topic], b"OFF");
    }

    #[test]
    fn the_last_event_is_the_one_that_began_last() {
        let mut last = HashMap::new();
        let mut told = |id, start_ms, text: Option<&str>| {
            let mut event = event(id, start_ms);
            event.description = text.map(|text| events::Description {
                text: text.into(),
                confirmed: text != "A bush.",
            });
            is_last(&mut last, &event).then(|| {
                let told: Value = serde_json::from_slice(&summary(&event, true)).unwrap();
                told["text"].as_str().unwrap().to_owned()
            })
        };
        assert_eq!(told(1, T0, None).unwrap(), "Person");
        assert_eq!(told(2, T0 + 5000, None).unwrap(), "Person");
        // Described late.
        assert_eq!(told(1, T0, Some("A man.")), None);
        assert_eq!(told(2, T0 + 5000, Some("A dog.")).unwrap(), "A dog.");
        assert_eq!(told(2, T0 + 5000, Some("A bush.")).unwrap(), "Person");
    }

    #[test]
    fn what_is_gone_is_taken_back() {
        let with = config(1883);
        let mut without = with.clone();
        let left = with.cameras.iter().filter(|c| c.name == "attic");
        without.cameras = left.cloned().collect();
        let topic = "ninelives";
        let mut kept: HashMap<String, Vec<u8>> = HashMap::new();
        kept.extend(states(topic, &with, &Present::default(), &[], &Seen::new()));
        kept.extend(discovery(topic, &with));
        kept.insert("ninelives/gate/picture".into(), b"JPEG".to_vec());
        kept.insert("ninelives/attic/picture".into(), b"JPEG".to_vec());
        let now = |config: &Config| {
            let mut now = states(topic, config, &Present::default(), &[], &Seen::new());
            now.extend(discovery(topic, config));
            now
        };
        assert!(gone(topic, &kept, &now(&with), &with).is_empty());
        let gone = gone(topic, &kept, &now(&without), &without);
        assert!(gone.iter().all(|name| name.contains("gate")), "{gone:?}");
        assert!(gone.is_sorted_by_key(|name| name.starts_with("ninelives/")));
        for name in [
            "homeassistant/binary_sensor/ninelives/gate_person/config",
            "ninelives/gate/person",
            "ninelives/gate/picture",
        ] {
            assert!(gone.iter().any(|g| g == name), "{name}");
        }
    }

    /// Accepts one connection and returns everything that arrives in a while.
    fn broker() -> (u16, std::thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serve = move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut all = vec![0; 4096];
            let n = stream.read(&mut all).unwrap();
            all.truncate(n);
            // CONNACK: accepted.
            stream.write_all(&[0x20, 2, 0, 0]).unwrap();
            let pause = Some(Duration::from_millis(700));
            stream.set_read_timeout(pause).unwrap();
            let mut some = [0; 4096];
            while let Ok(n @ 1..) = stream.read(&mut some) {
                all.extend(&some[..n]);
            }
            all
        };
        (port, std::thread::spawn(serve))
    }

    #[test]
    fn a_broker_gets_states_and_events() {
        let (port, broker) = broker();
        let config = config(port);
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        let mut follower = Follower::default();
        follower.look(T0, &db, None).unwrap();
        put(&mut db, event(1, T0));
        let news = follower.look(T0 + 1000, &db, None).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let status = CameraStatus {
            state: State::Recording,
            ..Default::default()
        };
        let cameras = [("gate".to_owned(), status)];
        let turned = DetectStatus {
            state: DetectState::Running,
            unusual_ms: Some(T0),
            ..Default::default()
        };
        let seen = Seen::from([("gate".to_owned(), turned)]);
        let pictures = HashMap::from([(1, b"JPEG!".to_vec())]);
        let present = db.there().unwrap().into_iter().collect();
        let mode = Mode {
            away: true,
            ..Mode::default()
        };
        runtime.block_on(async {
            let mut link = Link::open(config.mqtt.as_ref().unwrap(), dir.path()).unwrap();
            // Without a connection nothing is kept for later.
            link.publish(
                &config,
                &mode,
                &present,
                (&cameras, &seen),
                &news,
                &pictures,
            );
            assert!(link.kept.is_empty());
            for _ in 0..100 {
                if link.error().is_none() && link.connections.load(Ordering::Acquire) > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(link.error(), None);
            link.publish(
                &config,
                &mode,
                &present,
                (&cameras, &seen),
                &news,
                &pictures,
            );
            let kept = |name: &str| link.kept.get(name).map(Vec::as_slice);
            assert_eq!(kept("ninelives/gate/person"), Some(b"1".as_slice()));
            assert_eq!(kept("ninelives/gate/cat"), Some(b"0".as_slice()));
            let mark = Bookmark {
                camera: "gate".into(),
                text: "Water".into(),
                ..Bookmark::default()
            };
            link.marked(&config, &[mark]);
            assert!(!link.kept.contains_key("ninelives/bookmarks"));
            tokio::time::sleep(Duration::from_millis(300)).await;
        });
        // The next start knows what is there, but not at another broker.
        let settings = config.mqtt.as_ref().unwrap();
        let topics = |server| Remembered::load(&dir.path().join(FILE), server).topics;
        assert!(topics(&settings.server).contains("ninelives/gate/picture"));
        assert!(topics("10.0.0.9").is_empty());
        let all = broker.join().unwrap();
        // Between a topic and its content there is a number.
        let all =
            String::from_utf8_lossy(&all).replace(|c: char| c.is_control() || c == '\u{fffd}', "");
        for part in [
            "MQTT",
            "offline",
            "ninelives/statusonline",
            "ninelives/modeaway",
            "ninelives/gate/recordingON",
            "ninelives/gate/unusualON",
            "ninelives/gate/pictureJPEG!",
            "ninelives/gate/last{",
            "\"type\":\"new\"",
            "ninelives/bookmarks{",
            "\"text\":\"Water\"",
        ] {
            let found = all.contains(part);
            assert!(found, "{part} missing");
        }
    }

    #[test]
    fn it_is_told_what_was_known_earlier() {
        let mut event = crate::follow::tests::event(1, 1_798_061_400_000);
        event.zones = vec!["Street".into(), "Yard".into()];
        let news = News {
            what: What::Entered,
            event,
            earlier: vec![crate::follow::Earlier {
                object: config::Object::Dog,
                zones: vec!["Street".into()],
            }],
        };
        let told = super::told(&config(1883), &news);
        assert_eq!(told["type"], "entered");
        assert_eq!(
            told["earlier"],
            json!([{ "object": "dog", "zones": ["Street"] }])
        );
        assert_eq!(told["event"]["zones"], json!(["Street", "Yard"]));
    }
}
