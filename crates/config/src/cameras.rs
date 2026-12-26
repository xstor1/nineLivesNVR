//! Cameras that people manage on the web.
//!
//! `nvr.toml` belongs to the person who set the computer up and is often
//! mounted read-only. So the first change on the web copies all cameras to
//! `cameras.toml` among the data, and from then on that file counts.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value as Json};
use toml::{Table, Value};
use url::Url;

use crate::general::Files;
use crate::{Camera, Config, Problems, Storage};

const HEADER: &str = "\
# Written by the web pages. While this file exists, the cameras in nvr.toml do
# not count. It contains passwords.
";
/// Stands for what must not be shown.
const HIDDEN: &str = "[hidden]";
/// What the web may set. `password_env` is missing on purpose: who logs in must
/// not be able to send variables of the server somewhere.
const FIELDS: [&str; 19] = [
    "name",
    "title",
    "group",
    "enabled",
    "main",
    "sub",
    "username",
    "password",
    "transport",
    "keep_days",
    "keep_motion_days",
    "keep_events_days",
    "detect",
    "ptz_port",
    "own_events",
    "own_events_port",
    "onvif_username",
    "onvif_password",
    "sound",
];
/// Parts of an address that are a login, however short.
const LOGIN: [&str; 11] = [
    "user", "username", "usr", "password", "passwd", "pass", "pwd", "psw", "token", "key", "auth",
];
/// Parts of an address that are safe to show, whatever their value.
const PLAIN: [&str; 10] = [
    "channel",
    "subtype",
    "stream",
    "streamtype",
    "profile",
    "unicast",
    "proto",
    "transportmode",
    "resolution",
    "fps",
];

pub(crate) fn wrong(problem: impl Into<String>) -> Problems {
    Problems(vec![problem.into()])
}

/// Replaces a file in one step without ever making its content public.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&new, path)?;
    // Without this a power failure could bring the old file back.
    match path.parent() {
        Some(directory) => File::open(directory)?.sync_all(),
        None => Ok(()),
    }
}

/// A camera as the web may see it.
#[derive(Debug, Serialize)]
pub struct View {
    pub name: String,
    pub title: Option<String>,
    pub groups: Vec<String>,
    pub enabled: bool,
    /// Addresses without login and without what looks like one.
    pub main: String,
    pub sub: Option<String>,
    pub username: Option<String>,
    pub has_password: bool,
    pub transport: String,
    /// Missing where `[storage]` decides.
    pub keep_days: Option<Json>,
    pub keep_motion_days: Option<Json>,
    pub keep_events_days: Option<Json>,
    /// What this camera sets itself; the rest comes from `[detect]`.
    pub detect: Json,
    pub ptz_port: Option<i64>,
    pub own_events: Option<Json>,
    pub own_events_port: Option<i64>,
    pub onvif_username: Option<String>,
    pub has_onvif_password: bool,
    pub sound: bool,
}

/// All cameras in the form of the configuration, to be changed and saved.
pub struct Settings {
    files: Files,
    cameras: Vec<Table>,
    /// What is left of removed ones: how long their recordings are to stay.
    removed: Vec<Table>,
}

impl Settings {
    pub fn open(path: &Path) -> Result<Self, Problems> {
        let files = Files::read(path)?;
        let text = files.cameras.as_ref().unwrap_or(&files.main);
        let mut table: Table = crate::read_toml(text, "")?;
        let mut list = |name: &str| match table.remove(name) {
            Some(Value::Array(list)) => list
                .into_iter()
                .filter_map(|c| match c {
                    Value::Table(t) => Some(t),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let (cameras, removed) = (list("camera"), list("removed"));
        Ok(Self {
            files,
            cameras,
            removed,
        })
    }

    /// Whether cameras are already managed on the web.
    pub fn managed(&self) -> bool {
        self.files.cameras.is_some()
    }

    fn text(&self, cameras: &[Table]) -> Result<String, Problems> {
        let list = |of: &[Table]| Value::Array(of.iter().cloned().map(Value::Table).collect());
        let mut table = Table::from_iter([("camera".to_owned(), list(cameras))]);
        if !self.removed.is_empty() {
            table.insert("removed".to_owned(), list(&self.removed));
        }
        let text = toml::to_string(&table).map_err(|_| wrong("this cannot be saved"))?;
        Ok(format!("{HEADER}\n{text}"))
    }

    fn check(&self, cameras: &[Table]) -> Result<Config, Problems> {
        let mut files = self.files.clone();
        files.cameras = Some(self.text(cameras)?);
        files.parse()
    }

    /// Checks everything and replaces the file. Other processes notice.
    pub fn save(&mut self) -> Result<Config, Problems> {
        let config = self.check(&self.cameras)?;
        let text = self.text(&self.cameras)?;
        write_private(&self.files.cameras_path, &text)
            .map_err(|e| wrong(format!("the cameras cannot be saved: {e}")))?;
        self.files.cameras = Some(text);
        Ok(config)
    }

    pub fn views(&self) -> Vec<View> {
        let view = |c: &Table| {
            let text = |field: &str| c.get(field).and_then(Value::as_str).map(str::to_owned);
            let address = |field: &str| text(field).map(|a| shown(&a));
            let keep = |field: &str| serde_json::to_value(c.get(field)?).ok();
            let mut c = c.clone();
            gather_login(&mut c);
            View {
                name: text("name").unwrap_or_default(),
                title: text("title"),
                groups: groups(&c),
                enabled: c.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                main: address("main").unwrap_or_default(),
                sub: address("sub"),
                username: c.get("username").and_then(Value::as_str).map(str::to_owned),
                has_password: c.contains_key("password") || c.contains_key("password_env"),
                transport: text("transport").unwrap_or_else(|| "tcp".into()),
                keep_days: keep("keep_days"),
                keep_motion_days: keep("keep_motion_days"),
                keep_events_days: keep("keep_events_days"),
                ptz_port: c.get("ptz_port").and_then(Value::as_integer),
                own_events: keep("own_events"),
                own_events_port: c.get("own_events_port").and_then(Value::as_integer),
                onvif_username: text("onvif_username"),
                has_onvif_password: c.contains_key("onvif_password"),
                sound: c.get("sound").and_then(Value::as_bool).unwrap_or(false),
                detect: c
                    .get("detect")
                    .and_then(|d| serde_json::to_value(d).ok())
                    .unwrap_or_else(|| Json::Object(Map::new())),
            }
        };
        self.cameras.iter().map(view).collect()
    }

    fn place(&self, name: &str) -> Option<usize> {
        let named = |c: &Table| c.get("name").and_then(Value::as_str) == Some(name);
        self.cameras.iter().position(named)
    }

    pub fn has(&self, name: &str) -> bool {
        self.place(name).is_some()
    }

    /// Adds a camera, or changes the one with this name. Only what is in the
    /// patch changes; `null` removes a setting.
    pub fn change(&mut self, name: Option<&str>, patch: Map<String, Json>) -> Result<(), Problems> {
        let (place, camera) = self.changed(name, patch)?;
        match place {
            Some(place) => self.cameras[place] = camera,
            None => {
                let name = camera.get("name").cloned();
                self.removed.retain(|c| c.get("name") != name.as_ref());
                self.cameras.push(camera);
            }
        }
        Ok(())
    }

    /// What `change` would make of a camera, to try it before saving.
    pub fn preview(
        &self,
        name: Option<&str>,
        patch: Map<String, Json>,
    ) -> Result<Camera, Problems> {
        let (_, mut camera) = self.changed(name, patch)?;
        camera.insert("enabled".into(), true.into());
        camera.entry("name").or_insert_with(|| "new".into());
        // How long it would be kept says nothing about the connection.
        camera.insert("keep_days".into(), 1.into());
        let config = self.check(&[camera])?;
        config
            .cameras
            .first()
            .cloned()
            .ok_or_else(|| wrong("there is no camera"))
    }

    fn changed(
        &self,
        name: Option<&str>,
        mut patch: Map<String, Json>,
    ) -> Result<(Option<usize>, Table), Problems> {
        if let Some(field) = patch.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            return Err(wrong(format!("there is no setting {field:?}")));
        }
        let place = match name {
            Some(name) => Some(
                self.place(name)
                    .ok_or_else(|| wrong("there is no such camera"))?,
            ),
            None => None,
        };
        let mut old = place.map(|p| self.cameras[p].clone()).unwrap_or_default();
        if place.is_some() && patch.get("name").is_some_and(|n| n.as_str() != name) {
            return Err(wrong(
                "the short name cannot change, because the recordings are stored under it",
            ));
        }
        for field in [
            "title",
            "group",
            "sub",
            "username",
            "password",
            "onvif_username",
            "onvif_password",
        ] {
            // An empty field of a form means that there is nothing.
            if patch
                .get(field)
                .and_then(Json::as_str)
                .is_some_and(|v| v.trim().is_empty())
            {
                patch.insert(field.into(), Json::Null);
            }
        }
        for field in ["main", "sub"] {
            let Some(new) = patch.get(field).and_then(Json::as_str) else {
                continue;
            };
            let before = old.get(field).and_then(Value::as_str).unwrap_or_default();
            let whole = restored(new.trim(), before)
                .ok_or_else(|| wrong(format!("enter the whole address in place of {HIDDEN}")))?;
            // What is hidden may be a password, so it goes to the same device only.
            if new.contains(HIDDEN) && host(&whole).is_none_or(|h| !hosts(&old).contains(&h)) {
                return Err(wrong(format!(
                    "enter the whole address in place of {HIDDEN}, because it leads to another device"
                )));
            }
            patch.insert(field.into(), whole.into());
        }
        gather_login(&mut old);
        let mut camera = old.clone();
        let own_password = patch.contains_key("password");
        if own_password {
            camera.remove("password_env");
        }
        if patch.get("username").is_some_and(Json::is_null) {
            camera.remove("password");
            camera.remove("password_env");
        }
        if patch.get("onvif_username").is_some_and(Json::is_null) {
            camera.remove("onvif_password");
        }
        let own_onvif_password = patch.contains_key("onvif_password");
        let addresses =
            ["main", "sub"].map(|f| patch.get(f).and_then(Json::as_str).map(str::to_owned));
        merge(&mut camera, patch)?;
        // A login inside a new address is meant to be used.
        let login = addresses.iter().flatten().find_map(|a| login(a));
        if let Some((user, password)) = &login {
            camera.remove("password_env");
            camera.insert("username".into(), user.clone().into());
            camera.insert("password".into(), password.clone().into());
            let same = |a: &Option<String>| {
                a.as_deref()
                    .and_then(self::login)
                    .is_none_or(|l| Some(l) == login)
            };
            if !addresses.iter().all(same) {
                return Err(wrong("both streams need the same login"));
            }
            for field in ["main", "sub"] {
                if let Some(address) = camera.get(field).and_then(Value::as_str) {
                    let address = without_login(address);
                    camera.insert(field.into(), address.into());
                }
            }
        }
        // Otherwise anybody who gets in could have a password sent to themselves.
        let kept = ["password", "password_env"]
            .iter()
            .any(|f| old.contains_key(*f) && camera.get(*f) == old.get(*f));
        let known = hosts(&old);
        let elsewhere = hosts(&camera).iter().any(|h| !known.contains(h));
        if kept && !own_password && login.is_none() && elsewhere {
            return Err(wrong(
                "enter the password again, because the address leads to another device",
            ));
        }
        let kept = old.contains_key("onvif_password") && camera.contains_key("onvif_password");
        if kept && !own_onvif_password && elsewhere {
            return Err(wrong(
                "enter the password for ONVIF again, because the address leads to another device",
            ));
        }
        Ok((place, camera))
    }

    /// Recordings stay for as long as the camera said.
    pub fn remove(&mut self, name: &str) -> bool {
        let place = self.place(name);
        if let Some(place) = place {
            let mut camera = self.cameras.remove(place);
            camera.retain(|key, _| key == "name" || key.starts_with("keep_"));
            if camera.len() > 1 {
                self.removed.push(camera);
            }
        }
        place.is_some()
    }

    /// Cameras that are not named keep their order behind the others.
    pub fn arrange(&mut self, names: &[String]) {
        self.cameras.sort_by_key(|c| {
            let name = c.get("name").and_then(Value::as_str);
            names
                .iter()
                .position(|n| Some(n.as_str()) == name)
                .unwrap_or(usize::MAX)
        });
    }
}

impl Settings {
    /// Sets which cameras belong to which group. Other groups cease to exist.
    pub fn group(&mut self, all: &[(String, Vec<String>)]) {
        for camera in &mut self.cameras {
            let name = camera
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut of = Vec::new();
            for (group, members) in all {
                let group = group.trim();
                if members.iter().any(|m| m == name) && !group.is_empty() && !of.contains(&group) {
                    of.push(group);
                }
            }
            if of.is_empty() {
                camera.remove("group");
            } else {
                let of: Vec<_> = of.into_iter().map(Value::from).collect();
                camera.insert("group".into(), of.into());
            }
        }
    }
}

impl Storage {
    pub fn cameras_file(&self) -> PathBuf {
        self.data.join("cameras.toml")
    }
}

/// One name or a list of them.
fn groups(camera: &Table) -> Vec<String> {
    let names = match camera.get("group") {
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(one)) => vec![one.as_str()],
        _ => Vec::new(),
    };
    let names = names.into_iter().map(str::trim).filter(|n| !n.is_empty());
    names.map(str::to_owned).collect()
}

/// Changes a table as RFC 7396 changes JSON.
pub(crate) fn merge(table: &mut Table, patch: Map<String, Json>) -> Result<(), Problems> {
    for (key, value) in patch {
        match value {
            Json::Null => {
                table.remove(&key);
            }
            Json::Object(inner) => {
                let place = table
                    .entry(key)
                    .or_insert_with(|| Value::Table(Table::new()));
                if !place.is_table() {
                    *place = Value::Table(Table::new());
                }
                if let Value::Table(place) = place {
                    merge(place, inner)?;
                }
            }
            value => {
                let value = Value::try_from(value)
                    .map_err(|_| wrong(format!("{key} has a wrong value")))?;
                table.insert(key, value);
            }
        }
    }
    Ok(())
}

fn hosts(camera: &Table) -> Vec<String> {
    ["main", "sub"]
        .iter()
        .filter_map(|f| host(camera.get(*f)?.as_str()?))
        .collect()
}

fn host(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    Some(url.host_str()?.to_ascii_lowercase())
}

fn login(address: &str) -> Option<(String, String)> {
    let url = Url::parse(address).ok()?;
    let has = !url.username().is_empty() || url.password().is_some();
    has.then(|| {
        (
            crate::decode(url.username()),
            crate::decode(url.password().unwrap_or_default()),
        )
    })
}

fn without_login(address: &str) -> String {
    let bare = |mut url: Url| {
        let cleared = url.set_username("").and_then(|()| url.set_password(None));
        cleared.is_ok().then(|| url.to_string())
    };
    let url = Url::parse(address).ok().and_then(bare);
    url.unwrap_or_else(|| address.to_owned())
}

/// People write the login into the addresses; one place is easier to change.
fn gather_login(camera: &mut Table) {
    if camera.contains_key("username") {
        return;
    }
    let address = |f: &str| camera.get(f).and_then(Value::as_str);
    let of_main = address("main").and_then(login);
    let same = address("sub").is_none_or(|s| login(s) == of_main);
    let Some((user, password)) = of_main.filter(|_| same) else {
        return;
    };
    for field in ["main", "sub"] {
        if let Some(bare) = camera.get(field).and_then(Value::as_str).map(without_login) {
            camera.insert(field.into(), bare.into());
        }
    }
    camera.insert("username".into(), user.into());
    camera.insert("password".into(), password.into());
}

/// Settings inside an address, such as `channel=1`: where the name begins,
/// where the value does and where it ends. Some cameras join them by `_`.
fn pairs(address: &str) -> Vec<(usize, usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(equals) = address[from..].find('=').map(|i| from + i) {
        let name = address[from..equals]
            .rfind(|c: char| !c.is_ascii_alphanumeric())
            .map_or(from, |i| from + i + 1);
        let rest = &address[equals + 1..];
        let mut end = rest.find(['&', ';', '/', '?', '#']).unwrap_or(rest.len());
        if let Some(next) = rest[..end].find('=') {
            end = rest[..next].rfind('_').unwrap_or(end);
        }
        end += equals + 1;
        found.push((name, equals + 1, end));
        from = end;
    }
    found
}

/// An address that may be shown. Some cameras want the password inside it.
fn shown(address: &str) -> String {
    let Ok(url) = Url::parse(address) else {
        return String::new();
    };
    let bare = without_login(url.as_str());
    let mut result = String::new();
    let mut done = 0;
    for (name, value, end) in pairs(&bare) {
        let text = &bare[value..end];
        let name = bare[name..value - 1].to_ascii_lowercase();
        let digits = text.len() <= 3 && text.bytes().all(|b| b.is_ascii_digit());
        let short = digits && !LOGIN.contains(&name.as_str());
        let plain = PLAIN.contains(&name.as_str());
        if !short && !plain {
            result += &bare[done..value];
            result += HIDDEN;
            done = end;
        }
    }
    result + &bare[done..]
}

/// Puts back what `shown` left out. `None` if the old address does not have it.
fn restored(new: &str, old: &str) -> Option<String> {
    let mut before: Vec<_> = pairs(old)
        .into_iter()
        .map(|(n, v, e)| (&old[n..v], &old[v..e]))
        .collect();
    let mut result = String::new();
    let mut done = 0;
    for (name, value, end) in pairs(new) {
        if &new[value..end] != HIDDEN {
            continue;
        }
        let place = before.iter().position(|(n, _)| *n == &new[name..value])?;
        result += &new[done..value];
        result += before.remove(place).1;
        done = end;
    }
    result += &new[done..];
    (!result.contains(HIDDEN)).then_some(result)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;
    use crate::Watch;
    use serde_json::json;

    fn patch(value: Json) -> Map<String, Json> {
        value.as_object().unwrap().clone()
    }

    fn start(cameras: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display();
        let text = format!("[storage]\nrecordings='{root}/rec'\ndata='{root}'\n{cameras}");
        let path = dir.path().join("nvr.toml");
        fs::write(&path, text).unwrap();
        (dir, path)
    }

    const GATE: &str = "[[camera]]\nname='gate'\nmain='rtsp://me:hunter2@10.0.0.1/main?channel=1'\n\
         sub='rtsp://me:hunter2@10.0.0.1/sub'\n[camera.detect]\nmin_score=0.7\n";

    #[test]
    fn a_hidden_password_is_not_sent_to_another_device() {
        let (_dir, path) =
            start("[[camera]]\nname='gate'\nmain='http://10.0.0.1/flv?user=me&password=hunter2'\n");
        let settings = Settings::open(&path).unwrap();
        let main = settings.views()[0].main.clone();
        assert!(main.contains(HIDDEN) && !main.contains("hunter2"), "{main}");
        let elsewhere = main.replace("10.0.0.1", "10.6.6.6");
        let tried = settings.preview(Some("gate"), patch(json!({ "main": elsewhere })));
        let problem = tried.unwrap_err().to_string();
        assert!(problem.contains("another device") && !problem.contains("hunter2"));
        let sub = settings.preview(Some("gate"), patch(json!({ "sub": elsewhere })));
        assert!(sub.is_err());
        // Another picture of the same camera.
        let there = main.replace("/flv", "/small");
        let camera = settings.preview(Some("gate"), patch(json!({ "main": there })));
        let address = camera.unwrap().main.url_with_credentials();
        assert!(
            address
                .reveal()
                .ends_with("/small?user=me&password=hunter2")
        );
    }

    #[test]
    fn recordings_of_a_removed_camera_keep_their_time() {
        let (_dir, path) = start(&format!(
            "{GATE}[[camera]]\nname='yard'\nmain='rtsp://10.0.0.2/'\nkeep_days=90\n"
        ));
        let mut settings = Settings::open(&path).unwrap();
        assert!(settings.remove("yard") && settings.remove("gate"));
        let config = settings.save().unwrap();
        assert!(config.cameras.is_empty());
        let others = |c: &Config| -> Vec<_> {
            let days = |o: &crate::Other| c.storage.keeping_by(o.keep).all;
            c.others.iter().map(|o| (o.name.clone(), days(o))).collect()
        };
        // The other one had no wishes of its own.
        assert_eq!(others(&config), [("yard".to_owned(), Some(90.0))]);
        assert_eq!(others(&Config::load(&path).unwrap()).len(), 1);

        let mut settings = Settings::open(&path).unwrap();
        let again = json!({"name": "yard", "main": "rtsp://10.0.0.2/"});
        settings.change(None, patch(again)).unwrap();
        assert!(others(&settings.save().unwrap()).is_empty());
    }

    #[test]
    fn the_first_change_takes_all_cameras_over() {
        let (dir, path) = start(&format!(
            "{GATE}[[camera]]\nname='yard'\nmain='rtsp://10.0.0.2/'\n"
        ));
        let before = fs::read_to_string(&path).unwrap();
        let (config, mut watch) = Watch::start(&path).unwrap();
        assert_eq!(config.cameras.len(), 2);
        assert!(watch.changed().is_none());

        let mut settings = Settings::open(&path).unwrap();
        assert!(!settings.managed());
        settings
            .change(
                Some("gate"),
                patch(json!({"title": "Front gate", "detect": {"enabled": false}})),
            )
            .unwrap();
        settings
            .change(
                None,
                patch(json!({"name": "shed", "main": "rtsp://10.0.0.3/x"})),
            )
            .unwrap();
        settings.save().unwrap();

        let cameras = watch.changed().unwrap().unwrap().cameras;
        assert!(watch.changed().is_none());
        let names: Vec<_> = cameras.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["gate", "yard", "shed"]);
        assert_eq!(cameras[0].title, "Front gate");
        assert!(cameras[0].detect.is_none());
        let (user, password) = cameras[0].main.credentials.clone().unwrap();
        assert_eq!((user.as_str(), password.reveal()), ("me", "hunter2"));
        // Untouched cameras stay exactly as they were, so nobody has to restart them.
        assert_eq!(cameras[1], config.cameras[1]);
        assert_eq!(cameras[0].main, config.cameras[0].main);

        // The file of the owner is left alone, the new one is private.
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        let file = dir.path().join("cameras.toml");
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert!(Settings::open(&path).unwrap().managed());

        // Without the file the old cameras count again.
        fs::remove_file(file).unwrap();
        assert_eq!(watch.changed().unwrap().unwrap().cameras.len(), 2);
    }

    #[test]
    fn nothing_wrong_is_saved() {
        let (dir, path) = start(GATE);
        for (wrong, part) in [
            (json!({"main": "nonsense"}), "must be an address"),
            (json!({"main": "ftp://10.0.0.1/"}), "must be an address"),
            (json!({"keep_days": -1}), "keep_days"),
            (json!({"detect": {"only_zones": true}}), "at least one zone"),
            (
                json!({"detect": {"zones": [{"name": "a", "area": [[0, 0], [1, 0], [1, 1]], "size_m": [5, 5]}]}}),
                "rectangle",
            ),
            (
                json!({"detect": {"zones": [{"name": "a", "area": [[0, 0], [1, 0], [1, 1]],
                    "scale": [[0.4, 0.4], [0.6, 0.4], [0.6, 0.6], [0.4, 0.6]]}]}}),
                "needs size_m",
            ),
            (
                json!({"detect": {"zones": [{"name": "a", "area": [[0, 0], [1, 0], [1, 1], [0, 1]],
                    "size_m": [5, 5], "scale": [[0.4, 0.4], [0.6, 0.6], [0.6, 0.4], [0.4, 0.6]]}]}}),
                "rectangle",
            ),
            (
                json!({"detect": {"ignore": [{"objects": [], "area": [[0, 0], [1, 0], [1, 1]]}]}}),
                "needs objects",
            ),
            (
                json!({"detect": {"ignore": [{"objects": ["car"], "area": [[0, 0], [1, 0]]}]}}),
                "at least 3 points",
            ),
        ] {
            let mut settings = Settings::open(&path).unwrap();
            settings.change(Some("gate"), patch(wrong)).unwrap();
            let problems = settings.save().map(|_| ()).unwrap_err().to_string();
            assert!(problems.contains(part), "{problems}");
            assert!(!dir.path().join("cameras.toml").exists());
        }

        let mut settings = Settings::open(&path).unwrap();
        for wrong in [
            json!({"name": "other"}),
            json!({"password_env": "HOME"}),
            json!({"colour": "red"}),
            json!({"detect": {"zones": [null]}}),
        ] {
            assert!(
                settings.change(Some("gate"), patch(wrong.clone())).is_err(),
                "{wrong}"
            );
        }
        assert!(settings.change(Some("nobody"), Map::new()).is_err());
        settings
            .change(None, patch(json!({"name": "GATE", "main": "rtsp://h/"})))
            .unwrap();
        assert!(
            settings
                .save()
                .unwrap_err()
                .to_string()
                .contains("used twice")
        );
    }

    #[test]
    fn views_hide_everything_secret() {
        let (_dir, path) = start(
            "[[camera]]\nname='a'\nmain='rtsp://me:hunter2@h/user=me_password=hunter2_channel=1_stream=0.sdp?token=hunter2&subtype=1'\n\
             [[camera]]\nname='b'\nmain='rtsp://h/x'\nusername='u'\npassword='hunter2'\n",
        );
        let views = Settings::open(&path).unwrap().views();
        let text = serde_json::to_string(&views).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        assert_eq!(
            views[0].main,
            "rtsp://h/user=[hidden]_password=[hidden]_channel=1_stream=0.sdp?token=[hidden]&subtype=1"
        );
        assert_eq!(views[0].username.as_deref(), Some("me"));
        assert!(views[0].has_password && views[1].has_password);
    }

    #[test]
    fn hidden_parts_come_back() {
        let old = "rtsp://h/x?user=u&password=p_1&channel=1";
        assert_eq!(
            shown(old),
            "rtsp://h/x?user=[hidden]&password=[hidden]&channel=1"
        );
        let new = shown(old).replace("channel=1", "channel=2");
        assert_eq!(
            restored(&new, old).unwrap(),
            "rtsp://h/x?user=u&password=p_1&channel=2"
        );
        assert_eq!(restored("rtsp://h/y", old).unwrap(), "rtsp://h/y");
        assert_eq!(restored("rtsp://h/x?key=[hidden]", old), None);
    }

    #[test]
    fn a_short_password_is_hidden_too() {
        assert_eq!(
            shown("http://h/flv?user=1&password=123&channel=1"),
            "http://h/flv?user=[hidden]&password=[hidden]&channel=1"
        );
        assert_eq!(
            shown("rtsp://h/user=admin_password=888_channel=1_stream=0.sdp"),
            "rtsp://h/user=[hidden]_password=[hidden]_channel=1_stream=0.sdp"
        );
    }

    #[test]
    fn a_password_stays_with_its_device() {
        let (_dir, path) = start(GATE);
        let settings = Settings::open(&path).unwrap();
        let change = |value| settings.changed(Some("gate"), patch(value)).map(|(_, c)| c);
        let error = change(json!({"main": "rtsp://10.6.6.6/main"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("password again"), "{error}");
        // The same device, or a new password.
        assert!(change(json!({"main": "rtsp://10.0.0.1/other"})).is_ok());
        assert!(change(json!({"main": "rtsp://10.6.6.6/main", "password": "new"})).is_ok());
        let moved = change(json!({"main": "rtsp://me:n%23w@10.6.6.6/main", "sub": null})).unwrap();
        assert_eq!(moved["password"].as_str(), Some("n#w"));
        assert_eq!(moved["main"].as_str(), Some("rtsp://10.6.6.6/main"));
        // The one for ONVIF is another one and has to be entered as well.
        let (_dir, path) = start(&GATE.replace(
            "name='gate'\n",
            "name='gate'\nonvif_username='o'\nonvif_password='q'\n",
        ));
        let settings = Settings::open(&path).unwrap();
        let view = &settings.views()[0];
        assert!(view.has_onvif_password && view.onvif_username.as_deref() == Some("o"));
        let onvif = |value| settings.changed(Some("gate"), patch(value)).map(|(_, c)| c);
        let elsewhere = json!({"main": "rtsp://10.6.6.6/main", "sub": null, "password": "new"});
        let error = onvif(elsewhere).unwrap_err().to_string();
        assert!(error.contains("for ONVIF again"), "{error}");
        let none = onvif(json!({"onvif_username": ""})).unwrap();
        assert!(!none.contains_key("onvif_password") && none.contains_key("password"));
        // Nor does a hidden part of the address travel.
        let bare = change(json!({"username": ""})).unwrap();
        assert!(!bare.contains_key("password") && !bare.contains_key("username"));
    }

    #[test]
    fn cameras_can_be_tried_arranged_and_removed() {
        let (_dir, path) = start(&format!(
            "{GATE}[[camera]]\nname='yard'\nmain='rtsp://10.0.0.2/'\nenabled=false\n"
        ));
        let mut settings = Settings::open(&path).unwrap();
        let camera = settings
            .preview(None, patch(json!({"main": "rtsp://a:b@10.0.0.9/"})))
            .unwrap();
        assert_eq!(camera.main.credentials.unwrap().0, "a");
        assert!(settings.preview(Some("yard"), Map::new()).is_ok());
        // Without a second stream nothing is detected, so nothing would be kept.
        let nothing_kept = json!({"main": "rtsp://10.0.0.9/", "keep_days": 0});
        assert!(settings.preview(None, patch(nothing_kept)).is_ok());
        settings.arrange(&["yard".into()]);
        let names = |s: &Settings| s.views().into_iter().map(|v| v.name).collect::<Vec<_>>();
        assert_eq!(names(&settings), ["yard", "gate"]);
        settings.group(&[
            ("Outside".into(), vec!["yard".into(), "gate".into()]),
            (" ".into(), vec!["yard".into()]),
            ("Street".into(), vec!["gate".into()]),
        ]);
        let of = |s: &Settings| s.views().into_iter().map(|v| v.groups).collect::<Vec<_>>();
        assert_eq!(of(&settings), [vec!["Outside"], vec!["Outside", "Street"]]);
        assert_eq!(
            settings.save().unwrap().cameras[0].groups,
            ["Outside", "Street"]
        );
        settings.group(&[]);
        assert_eq!(of(&settings), [vec![""; 0], vec![]]);
        assert!(settings.remove("yard") && settings.remove("gate") && !settings.remove("gate"));
        assert!(settings.save().unwrap().cameras.is_empty());
    }
}
