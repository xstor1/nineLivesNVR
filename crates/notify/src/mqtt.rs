//! Publishes what happens over MQTT, for Home Assistant and other programs.
//!
//! | topic below `[mqtt] topic` | |
//! |---|---|
//! | `status` | `online` or `offline`, also after a crash |
//! | `mode` | `home` or `away`, as switched on the page |
//! | `events` | JSON for each event that began, ended, goes on, was described or recognised |
//! | `CAMERA/recording` | `ON` or `OFF` |
//! | `CAMERA/OBJECT` | how many are there now |
//! | `CAMERA/picture` | JPEG of the last event |

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use config::{Config, Mqtt, Object};
use index::{CameraStatus, State};
use rumqttc::{AsyncClient, ConnectionError, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::follow::{News, What};
use crate::mode::Mode;
use crate::title;

/// Messages that wait for the broker. More are dropped.
const WAITING: usize = 500;
const AGAIN: Duration = Duration::from_secs(10);

/// How many objects are there now, by camera.
type Present = BTreeMap<(String, Object), usize>;
type Topics = BTreeMap<String, Vec<u8>>;

/// The connection to one broker. Ends when it is dropped.
pub struct Link {
    settings: Mqtt,
    client: AsyncClient,
    task: tokio::task::JoinHandle<()>,
    /// Counts connections. After each one everything is published again.
    connections: Arc<AtomicU64>,
    error: Arc<Mutex<Option<String>>>,
    seen: u64,
    /// What the broker keeps for those who come later.
    kept: HashMap<String, Vec<u8>>,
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
        _ => "the connection to the broker broke".into(),
    }
}

impl Link {
    /// Has to run inside of the runtime. `None` if the settings are of no use.
    pub fn open(settings: &Mqtt) -> Option<Self> {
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
        Some(Self {
            settings: settings.clone(),
            client,
            task,
            connections,
            error,
            seen: 0,
            kept: HashMap::new(),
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
        cameras: &[(String, CameraStatus)],
        news: &[News],
        pictures: &HashMap<i64, Vec<u8>>,
    ) {
        if self.error().is_some() {
            return;
        }
        let connections = self.connections.load(Ordering::Acquire);
        if connections != self.seen {
            self.seen = connections;
            self.kept.clear();
        }
        let topic = self.settings.topic.clone();
        let mut states = states(&topic, config, present, cameras);
        states.insert(format!("{topic}/mode"), mode.name().into());
        if self.settings.discovery {
            states.extend(discovery(&topic, config));
        }
        for News { event, .. } in news {
            if let Some(picture) = pictures.get(&event.id) {
                states.insert(format!("{topic}/{}/picture", event.camera), picture.clone());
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
                return;
            }
            self.kept.insert(name, content);
        }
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

fn told(config: &Config, News { what, event }: &News) -> Value {
    let camera = config.cameras.iter().find(|c| c.name == event.camera);
    json!({
        "type": match what {
            What::Began => "new",
            What::Ended => "end",
            What::Resumed => "resumed",
            What::Described => "described",
            What::Recognised => "recognised",
        },
        "camera_title": camera.map(|c| &c.title),
        "event": event,
    })
}

/// Objects that are looked for on each camera.
fn looked_for(config: &Config) -> impl Iterator<Item = (&config::Camera, Object)> {
    let cameras = config.cameras.iter().filter(|_| config.detect.enabled);
    cameras.flat_map(|c| {
        let objects = c.detect.iter().flat_map(|d| d.objects.keys().copied());
        objects.map(move |o| (c, o))
    })
}

fn states(
    topic: &str,
    config: &Config,
    present: &Present,
    cameras: &[(String, CameraStatus)],
) -> Topics {
    let mut states = Topics::from([(format!("{topic}/status"), b"online".to_vec())]);
    for (name, status) in cameras {
        let recording = status.state == State::Recording;
        let text = if recording { "ON" } else { "OFF" };
        states.insert(format!("{topic}/{name}/recording"), text.into());
    }
    for (camera, object) in looked_for(config) {
        let count = present.get(&(camera.name.clone(), object)).unwrap_or(&0);
        let name = format!("{topic}/{}/{}", camera.name, object.name());
        states.insert(name, count.to_string().into());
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
        if camera.detect.is_some() && config.detect.enabled {
            let picture = json!({
                "name": "Last event",
                "content_type": "image/jpeg",
                "image_topic": format!("{base}/picture"),
            });
            add("image", camera, "picture", picture);
        }
    }
    for (camera, object) in looked_for(config) {
        let presence = json!({
            "name": title(object),
            "device_class": "occupancy",
            "state_topic": format!("{topic}/{}/{}", camera.name, object.name()),
            "value_template": "{{ 'ON' if value | int > 0 else 'OFF' }}",
        });
        add("binary_sensor", camera, object.name(), presence);
    }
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
                "homeassistant/image/ninelives/gate_picture/config",
            ]
        );
        let person: Value = serde_json::from_slice(&topics[names[2]]).unwrap();
        assert_eq!(person["state_topic"], "ninelives/gate/person");
        assert_eq!(person["device"]["name"], "Front gate");
        assert_eq!(person["unique_id"], "ninelives_gate_person");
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
        let pictures = HashMap::from([(1, b"JPEG!".to_vec())]);
        let mode = Mode {
            away: true,
            ..Mode::default()
        };
        runtime.block_on(async {
            let mut link = Link::open(config.mqtt.as_ref().unwrap()).unwrap();
            // Without a connection nothing is kept for later.
            link.publish(
                &config,
                &mode,
                &follower.present(),
                &cameras,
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
                &follower.present(),
                &cameras,
                &news,
                &pictures,
            );
            let kept = |name: &str| link.kept.get(name).map(Vec::as_slice);
            assert_eq!(kept("ninelives/gate/person"), Some(b"1".as_slice()));
            assert_eq!(kept("ninelives/gate/cat"), Some(b"0".as_slice()));
            tokio::time::sleep(Duration::from_millis(300)).await;
        });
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
            "ninelives/gate/pictureJPEG!",
            "\"type\":\"new\"",
        ] {
            let found = all.contains(part);
            assert!(found, "{part} missing");
        }
    }
}
