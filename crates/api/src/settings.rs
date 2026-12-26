//! Cameras and settings that are changed on the web.
//!
//! Passwords only come in. What goes out is made by `config::Settings::views`,
//! which leaves them out.

use std::collections::BTreeMap;
use std::path::{Path as FilePath, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use config::{Api, Config, General, Problems, Role, Secret, Settings, Stream, Watch};
use media::mp4::{Sample, StreamInfo};
use receive::Glance;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{error, info, warn};

use crate::code::{self, Fit};
use crate::log::Told;
use crate::order::Order;
use crate::{Shared, live, now_ms};

/// The configuration of Frigate can be long.
pub const LONGEST_FILE: usize = 2 << 20;
/// Areas of many corners.
pub const LONGEST_CAMERA: usize = 128 << 10;
/// Trials connect to cameras, which allow only a few connections.
pub const MOST_TRIALS: usize = 2;

/// Files outside the database that belong to the settings.
pub struct Place {
    pub config: PathBuf,
    /// Configuration of go2rtc. Without it the live view of a changed camera
    /// needs a restart by hand.
    pub go2rtc: Option<PathBuf>,
    /// Where the helper on this computer tells about new versions.
    pub update: Option<PathBuf>,
}

/// Something the person can correct, in words.
pub struct Refusal(pub StatusCode, pub Vec<String>);

impl From<Problems> for Refusal {
    fn from(Problems(problems): Problems) -> Self {
        Self(StatusCode::BAD_REQUEST, problems)
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let error = self.1.first().cloned().unwrap_or_default();
        (self.0, Json(json!({ "error": error, "problems": self.1 }))).into_response()
    }
}

pub fn refuse(text: &str) -> Refusal {
    Refusal(StatusCode::BAD_REQUEST, vec![text.to_owned()])
}

pub type Patch = Map<String, Value>;

/// Reads the settings, changes and saves them. One at a time, so that nobody
/// overwrites what another person has just saved.
async fn change(
    app: &Shared,
    headers: &HeaderMap,
    what: &'static str,
    change: impl FnOnce(&mut Settings) -> Result<(), Refusal> + Send + 'static,
) -> Result<Json<Value>, Refusal> {
    let work = move |path: &FilePath| -> Result<_, Refusal> {
        let mut settings = Settings::open(path)?;
        change(&mut settings)?;
        let config = settings.save()?;
        Ok((settings, config))
    };
    let settings = apply(app, headers, what, work).await?;
    Ok(Json(answer(app, &settings)))
}

/// Changes the settings and uses the new ones. Also if the browser goes away in the
/// middle, both happens before anybody else gets his turn.
async fn apply<T: Send + 'static>(
    app: &Shared,
    headers: &HeaderMap,
    what: &'static str,
    work: impl FnOnce(&FilePath) -> Result<(T, Config), Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    let (app, headers) = (app.clone(), headers.clone());
    let all = async move {
        let _turn = app.changing.lock().await;
        let path = app.place.config.clone();
        let work = tokio::task::spawn_blocking(move || work(&path)).await;
        let (settings, config) = work.map_err(|_| internal())??;
        let user = app.logins.user(&headers);
        info!(user = user.as_deref().unwrap_or("-"), "{what}");
        take_over(&app, config, Some(&headers)).await;
        Ok(settings)
    };
    tokio::spawn(all).await.map_err(|_| internal())?
}

pub fn internal() -> Refusal {
    Refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        vec!["internal error".into()],
    )
}

fn answer(app: &Shared, settings: &Settings) -> Value {
    let config = app.config();
    let (detect, storage) = (&config.detect, &config.storage);
    let keep = storage.keeping(None);
    json!({
        "cameras": settings.views(),
        "defaults": {
            "keep_days": keep.all,
            "keep_motion_days": keep.motion,
            "keep_events_days": keep.events,
            "detect": detect.enabled,
            "objects": detect.objects,
            "min_score": detect.min_score,
            "fps": detect.fps,
            "motion_threshold": detect.motion_threshold,
            "min_size": detect.min_size,
            "recognise": config.recognise.any(),
        },
    })
}

pub async fn list(State(app): State<Shared>) -> Result<Json<Value>, Refusal> {
    let path = app.place.config.clone();
    let settings = tokio::task::spawn_blocking(move || Settings::open(&path)).await;
    let settings = settings.map_err(|_| internal())??;
    Ok(Json(answer(&app, &settings)))
}

/// Which settings were changed, never to what.
fn names(patch: &Patch) -> String {
    let mut names = Vec::new();
    for (name, value) in patch {
        match value {
            Value::Object(section) if !section.is_empty() => {
                names.extend(section.keys().map(|k| format!("{name}.{k}")));
            }
            _ => names.push(name.clone()),
        }
    }
    names.join(", ")
}

pub async fn create(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    headers: HeaderMap,
    Json(patch): Json<Patch>,
) -> Result<Json<Value>, Refusal> {
    if let Some(name) = patch.get("name").and_then(Value::as_str) {
        told.camera(name);
    }
    let add = |s: &mut Settings| Ok(s.change(None, patch)?);
    change(&app, &headers, "a camera was added", add).await
}

pub async fn edit(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(camera): Path<String>,
    headers: HeaderMap,
    Json(patch): Json<Patch>,
) -> Result<Json<Value>, Refusal> {
    told.about(&names(&patch));
    let edit = move |s: &mut Settings| Ok(s.change(Some(&camera), patch)?);
    change(&app, &headers, "a camera was changed", edit).await
}

pub async fn remove(
    State(app): State<Shared>,
    Path(camera): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, Refusal> {
    let remove = move |s: &mut Settings| match s.remove(&camera) {
        true => Ok(()),
        false => Err(refuse("there is no such camera")),
    };
    change(&app, &headers, "a camera was removed", remove).await
}

pub async fn arrange(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(names): Json<Vec<String>>,
) -> Result<Json<Value>, Refusal> {
    let arrange = move |s: &mut Settings| {
        s.arrange(&names);
        Ok(())
    };
    change(&app, &headers, "the cameras were arranged", arrange).await
}

#[derive(Deserialize)]
pub struct Group {
    name: String,
    cameras: Vec<String>,
    /// Its name until now, if it gets another one.
    was: Option<String>,
}

pub async fn group(
    State(app): State<Shared>,
    headers: HeaderMap,
    Json(groups): Json<Vec<Group>>,
) -> Result<Json<Value>, Refusal> {
    let mine = app.clone();
    // All of it in one turn: a browser that goes away in the middle must not leave
    // messages about a name that no group has any more.
    let work = move |path: &FilePath| -> Result<_, Refusal> {
        let mut settings = Settings::open(path)?;
        let now = mine.config();
        let rules = &now.notify;
        let stays = |name: &String| {
            let same = |g: &Group| g.name.trim() == name || g.was.as_ref() == Some(name);
            groups.iter().any(same)
        };
        // Also of cameras that are switched off just now.
        let cameras = settings.views();
        let known = |name: &&String| cameras.iter().any(|c| c.groups.contains(name));
        for rule in rules {
            if let Some(gone) = rule.groups.iter().filter(known).find(|g| !stays(g)) {
                let name = &rule.name;
                return Err(refuse(&format!(
                    "the message {name:?} is about the group {gone:?}; change that message first"
                )));
            }
        }
        let renamed: Vec<_> = (groups.iter())
            .filter_map(|g| Some((g.was.clone()?, g.name.trim().to_owned())))
            .filter(|(was, name)| was != name && rules.iter().any(|r| r.groups.contains(was)))
            .collect();
        let groups: Vec<_> = groups.into_iter().map(|g| (g.name, g.cameras)).collect();
        settings.group(&groups);
        let mut before = Settings::open(path)?;
        let mut config = settings.save()?;
        if !renamed.is_empty() {
            let follow = || {
                let mut general = General::open(path)?;
                for (was, name) in &renamed {
                    general.rename_group(was, name)?;
                }
                general.save()
            };
            config = match follow() {
                Ok(config) => config,
                Err(e) => {
                    before.save()?;
                    return Err(e.into());
                }
            };
        }
        Ok((settings, config))
    };
    let settings = apply(&app, &headers, "the groups were changed", work).await?;
    Ok(Json(answer(&app, &settings)))
}

#[derive(Deserialize)]
pub struct Trial {
    /// A camera that exists, whose other settings are used.
    name: Option<String>,
    camera: Patch,
}

/// Connects to a camera and tells what it sends, before anything is saved.
pub async fn attempt(
    State(app): State<Shared>,
    Json(trial): Json<Trial>,
) -> Result<Json<Value>, Refusal> {
    let many = || {
        let text = "other cameras are being tried, wait a moment";
        Refusal(StatusCode::TOO_MANY_REQUESTS, vec![text.into()])
    };
    let _turn = app.trials.try_acquire().map_err(|_| many())?;
    let path = app.place.config.clone();
    let read = move || Settings::open(&path)?.preview(trial.name.as_deref(), trial.camera);
    let camera = tokio::task::spawn_blocking(read).await;
    let camera = camera.map_err(|_| internal())??;
    let api = app.config().api.clone();
    let login = live::login(app.place.go2rtc.as_deref()).await;
    let look = async |stream: Option<&Stream>| match stream {
        Some(stream) if stream.relayed.is_some() => {
            Some(relayed(&api, login.as_ref(), stream).await)
        }
        Some(stream) => Some(receive::glance(stream).await),
        None => None,
    };
    let (main, sub) = tokio::join!(look(Some(&camera.main)), look(camera.sub.as_ref()));
    Ok(Json(
        json!({ "main": main.map(seen), "sub": sub.map(seen) }),
    ))
}

/// Looks at a stream that go2rtc fetches, before it has it in its file.
async fn relayed(api: &Api, login: Option<&Secret>, stream: &Stream) -> Result<Glance, String> {
    // Several people may try cameras at once.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let name = &format!("try.{}", COUNT.fetch_add(1, Ordering::Relaxed));
    let away = |_| "go2rtc does not answer, it is needed for this kind of address".to_owned();
    let address = stream.url_with_credentials();
    let query: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("name", name)
        .append_pair("src", address.reveal())
        .finish();
    order(api, login, "PATCH", &format!("/api/streams?{query}"))
        .await
        .map_err(away)?;
    let there = Stream {
        url: api.relay(name),
        ..stream.clone()
    };
    let glance = receive::glance(&there).await;
    // It cannot remove the name from its file, where it never was, and says so.
    let _ = order(api, login, "DELETE", &format!("/api/streams?src={name}")).await;
    glance
}

#[derive(Deserialize)]
pub struct Search {
    /// As people write it, with or without a port.
    host: String,
    username: Option<String>,
    password: Option<config::Secret>,
    /// A known camera whose password is used if none is given.
    name: Option<String>,
    /// The login is one that the camera keeps for ONVIF only.
    #[serde(default)]
    onvif: bool,
}

/// Cameras answer within a second, but may wait on purpose so that not all do it at once.
const LISTENS_FOR: Duration = Duration::from_secs(3);

/// Which cameras are in the network, and which of them are recorded already.
pub async fn nearby(State(app): State<Shared>) -> Result<Json<Value>, Refusal> {
    let many = |_| refuse("other cameras are being tried, wait a moment");
    let _turn = app.trials.try_acquire().map_err(many)?;
    let found = tokio::task::spawn_blocking(|| onvif::nearby(LISTENS_FOR)).await;
    let found = found.map_err(|_| internal())?.map_err(|e| refuse(&e))?;
    Ok(Json(json!({ "cameras": known(&found, &app.config()) })))
}

/// `title` is that of the camera that is recorded from there.
pub(crate) fn known(found: &[onvif::Nearby], config: &config::Config) -> Vec<Value> {
    let title = |host: &str| {
        let mut cameras = config.cameras.iter();
        let here = |c: &&config::Camera| {
            let relayed = c.main.relayed.as_ref();
            relayed.map_or(&c.main.url, |r| &r.url).host_str() == Some(host)
        };
        cameras.find(here).map(|c| c.title.clone())
    };
    let show = |n: &onvif::Nearby| json!({ "host": n.host, "port": n.port, "name": n.name, "model": n.model, "title": title(&n.host.to_string()) });
    found.iter().map(show).collect()
}

/// Asks a camera for its streams and whether it can be turned.
pub async fn find(
    State(app): State<Shared>,
    Json(given): Json<Search>,
) -> Result<Json<Value>, Refusal> {
    let many = |_| refuse("other cameras are being tried, wait a moment");
    let _turn = app.trials.try_acquire().map_err(many)?;
    let path = app.place.config.clone();
    let look = move || {
        let wrong = || refuse("enter the address of the camera, such as 192.168.1.20");
        let typed = given.host.trim();
        let bare = typed.split_once("://").map_or(typed, |(_, rest)| rest);
        let url = url::Url::parse(&format!("http://{bare}")).map_err(|_| wrong())?;
        let host = url.host_str().ok_or_else(wrong)?.to_owned();
        let user = given.username.filter(|u| !u.is_empty());
        let login = match (user, given.password, given.name) {
            (Some(user), Some(password), _) => Some((user, password)),
            (Some(user), None, Some(name)) => {
                // Refuses to use a password for another device.
                let mut patch = Patch::new();
                patch.insert("main".into(), json!(format!("rtsp://{host}/")));
                patch.insert("sub".into(), Value::Null);
                let (used, unused) = if given.onvif {
                    ("onvif_username", None)
                } else {
                    ("username", Some("onvif_username"))
                };
                patch.insert(used.into(), json!(user));
                if let Some(unused) = unused {
                    patch.insert(unused.into(), Value::Null);
                }
                patch.insert("ptz_port".into(), json!(80));
                let camera = Settings::open(&path)?.preview(Some(&name), patch)?;
                camera.turning.and_then(|t| t.credentials)
            }
            (Some(user), None, None) => Some((user, config::Secret::new(""))),
            (None, _, _) => None,
        };
        // A port that belongs to video says nothing about this.
        let port = url.port().filter(|p| *p != 554);
        let found = match port {
            Some(port) => onvif::Device::open(&host, port, &login).map(|d| (port, d)),
            None => onvif::find(&host, &login),
        };
        let (port, device) = found.map_err(|e| refuse(&e))?;
        let streams = device.streams().map_err(|e| refuse(&e))?;
        let streams: Vec<_> = streams
            .into_iter()
            .map(|s| {
                json!({ "name": s.name, "codec": s.codec, "width": s.width,
                    "height": s.height, "url": s.url })
            })
            .collect();
        // Some tell about events, but not which. Then nothing is known.
        let events = device.offers().unwrap_or_default();
        let turns = device.movable().is_ok();
        Ok(Json(
            json!({ "port": port, "streams": streams, "turns": turns,
            "own_events": events }),
        ))
    };
    tokio::task::spawn_blocking(look)
        .await
        .map_err(|_| internal())?
}

fn seen(result: Result<Glance, String>) -> Value {
    let glance = match result {
        Ok(glance) => glance,
        Err(error) => return json!({ "error": error }),
    };
    let (width, height) = (glance.width, glance.height);
    let info = StreamInfo {
        entry: glance.entry,
        codec: glance.codec,
        width: u16::try_from(width).unwrap_or(u16::MAX),
        height: u16::try_from(height).unwrap_or(u16::MAX),
        sound: None,
    };
    let sample = Sample {
        duration: 90_000,
        offset: 0,
        key: true,
        data: glance.picture,
    };
    let video = [
        media::mp4::header(&info),
        media::mp4::fragment(1, 0, &[sample]),
    ]
    .concat();
    json!({
        "codec": info.codec,
        "width": width,
        "height": height,
        "sound": glance.sound,
        "fps": (glance.fps * 10.0).round() / 10.0,
        // A video with a single picture, which any browser can show.
        "picture": BASE64_STANDARD.encode(Order::picture(video)),
    })
}

#[derive(Deserialize)]
pub struct Frigate {
    text: String,
    #[serde(default)]
    variables: BTreeMap<String, String>,
    /// Names of cameras to add. Without it nothing is saved.
    take: Option<Vec<String>>,
}

/// Shows what would be taken over from Frigate, or takes it over.
pub async fn frigate(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    headers: HeaderMap,
    Json(given): Json<Frigate>,
) -> Result<Json<Value>, Refusal> {
    let read = move || import::frigate(&given.text, &given.variables);
    let import = tokio::task::spawn_blocking(read).await;
    let import = import.map_err(|_| internal())?.map_err(|e| refuse(&e))?;
    if let Some(names) = given.take {
        told.about(&names.join(", "));
        let add = move |s: &mut Settings| {
            for camera in import.cameras {
                if let Some(settings) = camera.settings.filter(|_| names.contains(&camera.name)) {
                    s.change(None, settings)?;
                }
            }
            Ok(())
        };
        return change(&app, &headers, "cameras of Frigate were added", add).await;
    }
    told.nothing();
    let path = app.place.config.clone();
    let settings = tokio::task::spawn_blocking(move || Settings::open(&path)).await;
    let settings = settings.map_err(|_| internal())??;
    let known: Vec<_> = settings
        .views()
        .into_iter()
        .map(|v| (v.name, v.main))
        .collect();
    let cameras: Vec<_> = import
        .cameras
        .into_iter()
        .map(|c| described(c, &known))
        .collect();
    Ok(Json(
        json!({ "cameras": cameras, "missing": import.missing, "storage": import.storage }),
    ))
}

/// What a person needs to decide, without addresses, which contain passwords.
fn described(camera: import::Found, known: &[(String, String)]) -> Value {
    let of = |key: &str| camera.settings.as_ref().and_then(|s| s.get(key)).cloned();
    let host = |address: &str| {
        let url = url::Url::parse(address).ok()?;
        url.host_str().map(str::to_owned)
    };
    let main = of("main").and_then(|m| host(m.as_str()?));
    let same_name = |n: &str| n.eq_ignore_ascii_case(&camera.name);
    let named = known.iter().any(|(n, _)| same_name(n));
    let there = known.iter().any(|(_, m)| main.is_some() && host(m) == main);
    let detect = of("detect").unwrap_or_default();
    let count = |key: &str| {
        detect
            .get(key)
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    };
    json!({
        "name": camera.name,
        "title": of("title"),
        "host": main,
        "groups": of("group").unwrap_or_else(|| json!([])),
        "possible": camera.settings.is_some() && !named,
        "known": if named { json!("name") } else if there { json!("device") } else { Value::Null },
        "enabled": of("enabled") != Some(Value::Bool(false)),
        "detect": of("sub").is_some() && detect.get("enabled") != Some(&Value::Bool(false)),
        "objects": detect.get("objects"),
        "zones": count("zones"),
        "masks": count("masks"),
        "notes": camera.notes,
    })
}

fn shown(general: &General, app: &Shared) -> Result<Value, Refusal> {
    let config = app.config();
    // One camera may say something else, so ask what really runs.
    let people = general.users()?.into_iter();
    let people: Vec<_> = people
        .map(|u| {
            json!({ "name": u.name, "role": u.role, "cameras": u.cameras, "code": u.code_key.is_some(), "passkeys": app.logins.passkeys.of(&u.name).len() })
        })
        .collect();
    let looks = config.cameras.iter().any(|c| c.detect.is_some());
    Ok(json!({
        "values": general.values(),
        "defaults": General::defaults(),
        "users": people,
        "detects": looks,
        "messages": general.views()?,
        "notices": app.notices.state(),
        "copies": app.copies.shown(),
        "backup": app.backup.shown(),
        // Set where the server was installed.
        "fixed": {
            "recordings": config.storage.recordings,
            "data": config.storage.data,
            "exports": config.storage.exports,
            "listen": config.api.listen.to_string(),
            "https": config.api.https,
        },
    }))
}

pub async fn general(State(app): State<Shared>) -> Result<Json<Value>, Refusal> {
    let path = app.place.config.clone();
    let general = tokio::task::spawn_blocking(move || General::open(&path)).await;
    let general = general.map_err(|_| internal())??;
    Ok(Json(shown(&general, &app)?))
}

pub async fn change_general(
    app: &Shared,
    headers: &HeaderMap,
    what: &'static str,
    change: impl FnOnce(&mut General) -> Result<(), Refusal> + Send + 'static,
) -> Result<Json<Value>, Refusal> {
    let work = move |path: &FilePath| -> Result<_, Refusal> {
        let mut general = General::open(path)?;
        change(&mut general)?;
        let config = general.save()?;
        Ok((general, config))
    };
    let general = apply(app, headers, what, work).await?;
    Ok(Json(shown(&general, app)?))
}

pub async fn edit_general(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    headers: HeaderMap,
    Json(patch): Json<Patch>,
) -> Result<Json<Value>, Refusal> {
    told.about(&names(&patch));
    let recordings = app.config().storage.recordings.clone();
    let edit = move |g: &mut General| {
        g.change(patch)?;
        let wanted = g.values()["storage"]["min_free_gb"].as_f64();
        // The disk may be gone just now; then nobody knows.
        if let (Some(wanted), Ok(disk)) = (wanted, rustix::fs::statvfs(&recordings)) {
            let half = (disk.f_blocks * disk.f_frsize) as f64 / 2e9;
            if wanted > half {
                let problem =
                    format!("no more than half of the disk can be kept free, that is {half:.0} GB");
                return Err(Problems(vec![problem]).into());
            }
        }
        Ok(())
    };
    change_general(&app, &headers, "the settings were changed", edit).await
}

#[derive(Deserialize)]
pub struct Person {
    /// Can be left out for somebody who is known.
    password: Option<config::Secret>,
    role: Option<Role>,
    /// The only ones to be seen. `null` stands for all, left out changes nothing.
    #[serde(default, deserialize_with = "given")]
    cameras: Option<Option<Vec<String>>>,
}

/// Tells `null` from what is left out.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

/// Adds somebody who may log in, or changes the password, the role or the cameras.
pub async fn set_user(
    State(app): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
    Json(given): Json<Person>,
) -> Result<Json<Value>, Refusal> {
    let name = name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(refuse("the name needs 1 to 64 characters"));
    }
    if let Some(password) = &given.password {
        if password.reveal().chars().count() < 8 {
            return Err(refuse("the password needs at least 8 characters"));
        }
        if password.reveal().len() > 1000 {
            return Err(refuse("the password is too long"));
        }
    }
    let set = move |g: &mut General| {
        if given.password.is_none() && !g.users()?.iter().any(|u| u.name == name) {
            return Err(refuse("a new person needs a password"));
        }
        let hash = given
            .password
            .map(|p| crate::hash_password(p.reveal()).map_err(|_| internal()))
            .transpose()?;
        let cameras = given.cameras.as_ref().map(Option::as_deref);
        Ok(g.set_user(&name, hash.as_deref(), given.role, cameras)?)
    };
    change_general(&app, &headers, "a login was set", set).await
}

fn has(general: &General, name: &str) -> Result<(), Refusal> {
    let users = general.users()?;
    let there = users.iter().any(|u| u.name == name);
    there
        .then_some(())
        .ok_or_else(|| refuse("there is no such person"))
}

/// A new key for the phone of somebody. Nothing is changed before the phone has shown a
/// code that fits.
pub async fn offer_code(Path(name): Path<String>) -> Result<Response, Refusal> {
    let offer = code::offer(&name).map_err(|e| {
        warn!("cannot make a key for codes: {e}");
        refuse("a key for this person cannot be made")
    })?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(offer)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phone {
    key: Secret,
    code: String,
}

pub async fn set_code(
    State(app): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
    Json(phone): Json<Phone>,
) -> Result<Json<Value>, Refusal> {
    if !config::valid_code_key(phone.key.reveal()) {
        return Err(refuse("this is not a key"));
    }
    match code::fits(&phone.key, &phone.code, now_ms()) {
        Fit::Good => {}
        Fit::Wrong => {
            return Err(refuse(
                "this code does not fit. Enter the six digits that the app shows now",
            ));
        }
        Fit::Minutes(minutes) => {
            return Err(refuse(&format!(
                "the clocks of the server and the phone are {minutes} min apart. Set the wrong one, then codes will fit"
            )));
        }
    }
    let set = move |g: &mut General| {
        has(g, &name)?;
        Ok(g.set_code_key(&name, Some(phone.key.reveal()))?)
    };
    change_general(&app, &headers, "a login needs a code", set).await
}

pub async fn remove_code(
    State(app): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, Refusal> {
    let remove = move |g: &mut General| {
        has(g, &name)?;
        Ok(g.set_code_key(&name, None)?)
    };
    change_general(&app, &headers, "a login needs no code any more", remove).await
}

pub async fn remove_user(
    State(app): State<Shared>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, Refusal> {
    let open = app.reachable || !app.config().api.listen.ip().is_loopback();
    let remove = move |g: &mut General| {
        has(g, &name)?;
        if g.users()?.len() == 1 && open {
            return Err(refuse(
                "the last person has to stay, or anybody in the network could come in",
            ));
        }
        Ok(g.remove_user(&name)?)
    };
    change_general(&app, &headers, "a login was removed", remove).await
}

/// Uses new settings in this process and in go2rtc. The recorder and the
/// analysis notice the new file themselves.
async fn take_over(app: &Shared, mut config: Config, headers: Option<&HeaderMap>) {
    // Another address counts only after a start. Until then the network can ask.
    if app.reachable && config.api.user.is_empty() && app.logins.required() {
        warn!("the logins stay until the program starts again, others can reach it");
        config.api.user.clone_from(&app.config().api.user);
    }
    let (mine, users, here) = (app.clone(), config.api.user.clone(), headers.cloned());
    let set = move || mine.logins.set_users(users, here.as_ref());
    if tokio::task::spawn_blocking(set).await.is_err() {
        error!("cannot take over who may log in");
    }
    app.set_config(config);
    if let Some(file) = app.place.go2rtc.clone() {
        let (api, cameras) = (app.config().api.clone(), app.cameras());
        let written = tokio::task::spawn_blocking(move || {
            let key = live::go2rtc_key(&file)?;
            let text = live::go2rtc_config(&api, &cameras, &key);
            // An unchanged file would interrupt all live views for nothing.
            let same = std::fs::read_to_string(&file).is_ok_and(|old| old == text);
            let written = (!same).then(|| config::write_private(&file, &text));
            anyhow::Ok(written.transpose()?)
        });
        match written.await {
            Ok(Ok(None)) => {}
            Ok(Ok(Some(()))) => {
                if let Err(e) = restart(app).await {
                    warn!("go2rtc does not take over the new cameras: {e}");
                }
            }
            Ok(Err(e)) => error!("cannot write the configuration of go2rtc: {e}"),
            Err(_) => error!("cannot write the configuration of go2rtc"),
        }
    }
}

/// go2rtc starts itself again and reads its file.
async fn restart(app: &Shared) -> std::io::Result<()> {
    let login = live::login(app.place.go2rtc.as_deref()).await;
    order(&app.config().api, login.as_ref(), "POST", "/api/restart").await
}

async fn order(api: &Api, login: Option<&Secret>, method: &str, path: &str) -> std::io::Result<()> {
    let host = api.go2rtc.host_str().unwrap_or("127.0.0.1");
    let port = api.go2rtc.port().unwrap_or(80);
    let ask = async {
        let mut server =
            tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port)).await?;
        let login = login.map(|l| format!("Authorization: {}\r\n", l.reveal()));
        let login = login.unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\n{login}Content-Length: 0\r\nConnection: close\r\n\r\n"
        );
        server.write_all(request.as_bytes()).await?;
        let mut answer = [0; 12];
        // It may be gone before it answers.
        match server.read_exact(&mut answer).await {
            Ok(_) if !answer.ends_with(b"200") => Err(std::io::Error::other("it refused")),
            _ => Ok(()),
        }
    };
    let ask = tokio::time::timeout(Duration::from_secs(5), ask);
    ask.await
        .unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
}

/// Follows changes made by hand, and brings go2rtc up to date after a start.
pub async fn follow(app: Shared, mut watch: Watch) {
    take_over(&app, Config::clone(&app.config()), None).await;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        // Read only when it is our turn, or an older state could replace a newer one.
        let _turn = app.changing.lock().await;
        match watch.changed() {
            Some(Ok(config)) => take_over(&app, config, None).await,
            Some(Err(e)) => error!("the settings stay as they were, {e}"),
            None => {}
        }
    }
}
