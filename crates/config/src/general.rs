//! Settings for the whole program that people change on the web.
//!
//! Like cameras, they are written to a file among the data, `settings.toml`.
//! While it exists, the settings listed here do not count in `nvr.toml`.
//! Addresses and directories can only be set there.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};
use toml::{Table, Value};

use crate::cameras::{merge, write_private, wrong};
use crate::notify::{default_topic, web_address};
use crate::{Config, Detect, Problems, RawConfig, Role, Storage, User, read_toml};

const HEADER: &str = "\
# Written by the web pages. While this file exists, the same settings in
# nvr.toml do not count.
";

const MANAGED: [(&str, &[&str]); 8] = [
    (
        "storage",
        &[
            "keep_days",
            "keep_motion_days",
            "keep_events_days",
            "before_event_s",
            "after_event_s",
            "min_free_gb",
            "max_gb",
            "backup",
        ],
    ),
    (
        "detect",
        &[
            "enabled",
            "objects",
            "min_score",
            "min_scores",
            "fps",
            "motion_threshold",
            "min_size",
            "keep_days",
        ],
    ),
    ("search", &["enabled"]),
    ("describe", &["enabled", "server", "model"]),
    ("recognise", &["plates", "faces", "pets"]),
    ("alive", &["enabled", "url"]),
    (
        "mqtt",
        &[
            "enabled",
            "server",
            "username",
            "password",
            "encrypted",
            "certificate",
            "topic",
            "discovery",
        ],
    ),
    (
        "copies",
        &[
            "enabled",
            "url",
            "username",
            "password",
            "keep_days",
            "max_mbit",
        ],
    ),
];

impl Storage {
    pub fn settings_file(&self) -> PathBuf {
        self.data.join("settings.toml")
    }
}

/// All files that make the configuration.
#[derive(Clone)]
pub(crate) struct Files {
    pub main: String,
    pub cameras: Option<String>,
    pub settings: Option<String>,
    pub cameras_path: PathBuf,
    pub settings_path: PathBuf,
}

impl Files {
    pub fn read(path: &Path) -> Result<Self, Problems> {
        let failed = |path: &Path, e| wrong(format!("cannot read {}: {e}", path.display()));
        let main = fs::read_to_string(path).map_err(|e| failed(path, e))?;
        let storage = read_toml::<RawConfig>(&main, "")?.storage;
        let (cameras_path, settings_path) = (storage.cameras_file(), storage.settings_file());
        // Any other error than this one says nothing about what is in the file.
        let if_there = |path: &Path| match fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(failed(path, e)),
        };
        Ok(Self {
            main,
            cameras: if_there(&cameras_path)?,
            settings: if_there(&settings_path)?,
            cameras_path,
            settings_path,
        })
    }

    pub fn parse(&self) -> Result<Config, Problems> {
        let env = |name: &str| std::env::var(name).ok();
        let (cameras, settings) = (self.cameras.as_deref(), self.settings.as_deref());
        Config::parse_with(&self.main, cameras, settings, env)
    }
}

/// Puts the content of `settings.toml` in place of what `nvr.toml` says.
pub(crate) fn laid_over(main: &str, settings: &str) -> Result<RawConfig, Problems> {
    let mut all: Table = read_toml(main, "")?;
    let own: Table = read_toml(settings, "settings.toml, ")?;
    for (section, keys) in MANAGED {
        let place = all
            .entry(section)
            .or_insert_with(|| Value::Table(Table::new()));
        let Value::Table(place) = place else { continue };
        // Passwords go to another disk with it, so whoever has said no in `nvr.toml` is
        // heard until the web says something else.
        let copies = place
            .get("backup")
            .filter(|_| section == "storage")
            .cloned();
        for key in keys {
            place.remove(*key);
        }
        if let Some(copies) = copies {
            place.insert("backup".into(), copies);
        }
    }
    for (section, content) in own {
        let place = all
            .entry(section.clone())
            .or_insert_with(|| Value::Table(Table::new()));
        match (place, content) {
            (Value::Table(place), Value::Table(content)) => place.extend(content),
            (place, content @ Value::Array(_)) => *place = content,
            _ => {
                return Err(wrong(format!(
                    "settings.toml: [{section}] is not a section"
                )));
            }
        }
    }
    // Without an address there is nobody to ask.
    for (section, address) in [
        ("describe", "server"),
        ("mqtt", "server"),
        ("alive", "url"),
        ("copies", "url"),
    ] {
        if !all.get(section).is_some_and(|s| s.get(address).is_some()) {
            all.remove(section);
        }
    }
    all.try_into().map_err(|e: toml::de::Error| {
        wrong(format!(
            "settings.toml: {}",
            crate::safe_message(e.message())
        ))
    })
}

/// The settings, to be changed and saved.
pub struct General {
    files: Files,
    table: Table,
}

impl General {
    pub fn open(path: &Path) -> Result<Self, Problems> {
        let files = Files::read(path)?;
        let table = match &files.settings {
            Some(own) => {
                let mut table: Table = read_toml(own, "settings.toml, ")?;
                // The one thing that counts from there as well, see `laid_over`.
                let main: Table = read_toml(&files.main, "")?;
                if let Some(copies) = main.get("storage").and_then(|s| s.get("backup"))
                    && let Value::Table(storage) = table
                        .entry("storage")
                        .or_insert_with(|| Value::Table(Table::new()))
                    && !storage.contains_key("backup")
                {
                    storage.insert("backup".into(), copies.clone());
                }
                table
            }
            None => managed(&read_toml(&files.main, "")?),
        };
        Ok(Self { files, table })
    }

    /// What is set, without what is only a default.
    /// That there is a password is all that anybody learns about it.
    pub fn values(&self) -> Json {
        let mut values = managed(&self.table);
        for section in ["mqtt", "copies"] {
            if let Some(Value::Table(section)) = values.get_mut(section)
                && section.contains_key("password")
            {
                section.insert("password".into(), true.into());
            }
        }
        if let Some(Value::Table(alive)) = values.get_mut("alive")
            && let Some(url) = alive.remove("url")
        {
            let url = url.as_str().and_then(web_address);
            let host = url.as_ref().and_then(|u| u.host_str()).unwrap_or_default();
            alive.insert("host".into(), host.into());
        }
        serde_json::to_value(values).unwrap_or_default()
    }

    /// Only what is in the patch changes; `null` returns to the default.
    pub fn change(&mut self, patch: Map<String, Json>) -> Result<(), Problems> {
        for (section, content) in &patch {
            let keys = MANAGED.iter().find(|(name, _)| name == section);
            let (Some((_, keys)), Some(content)) = (keys, content.as_object()) else {
                return Err(wrong(format!("there are no settings {section:?}")));
            };
            if let Some(key) = content.keys().find(|k| !keys.contains(&k.as_str())) {
                return Err(wrong(format!("there is no setting {key:?} in {section:?}")));
            }
        }
        // Whom a password is for.
        let places = |t: &Table| {
            let text = |section: &str, key: &str| t.get(section)?.get(key)?.as_str();
            let copies = text("copies", "url").and_then(web_address);
            [
                text("mqtt", "server").map(str::to_owned),
                copies.map(|u| u.origin().ascii_serialization()),
            ]
        };
        let encrypted = |t: &Table| {
            let on = t.get("mqtt").and_then(|m| m.get("encrypted"));
            on.and_then(Value::as_bool).unwrap_or_default()
        };
        let trusted = |t: &Table| t.get("mqtt").and_then(|m| m.get("certificate")).cloned();
        let (was_encrypted, trusted_before) = (encrypted(&self.table), trusted(&self.table));
        let old = places(&self.table);
        let named =
            ["mqtt", "copies"].map(|s| patch.get(s).is_some_and(|p| p.get("password").is_some()));
        merge(&mut self.table, patch)?;
        let new = places(&self.table);
        let all = [("mqtt", "MQTT"), ("copies", "the copies")].into_iter();
        for ((((section, title), old), new), named) in all.zip(old).zip(new).zip(named) {
            let has = self.table.get(section).and_then(|s| s.get("password"));
            // Or anybody with a login could have it sent to a computer of their own.
            if old.is_some() && new != old && !named && has.is_some() {
                return Err(wrong(format!(
                    "enter the password of {title} again, because the server is another one"
                )));
            }
            // Or anybody with a login could make it readable for the network.
            if section != "mqtt" || !was_encrypted || named || has.is_none() {
                continue;
            }
            let why = if !encrypted(&self.table) {
                "it will be sent in clear"
            } else if trusted(&self.table) != trusted_before {
                "another certificate will be trusted"
            } else {
                continue;
            };
            return Err(wrong(format!(
                "enter the password of {title} again, because {why}"
            )));
        }
        Ok(())
    }

    fn messages(&self) -> Result<Vec<Value>, Problems> {
        let main: Table = read_toml(&self.files.main, "")?;
        let of = |t: &Table| t.get("notify")?.as_array().cloned();
        Ok(of(&self.table).or_else(|| of(&main)).unwrap_or_default())
    }

    /// Whom to tell, without what is secret in it.
    pub fn views(&self) -> Result<Json, Problems> {
        let messages = self.messages()?.into_iter().map(|m| {
            let mut view = serde_json::to_value(m).unwrap_or_default();
            if let Some(view) = view.as_object_mut() {
                let host = |u: &Json| Some(web_address(u.as_str()?)?.host_str()?.to_owned());
                let host = view.remove("url").as_ref().and_then(host);
                view.insert("host".into(), host.into());
                let token = view.remove("token").is_some();
                view.insert("token".into(), token.into());
            }
            view
        });
        Ok(messages.collect())
    }

    /// Adds one, or changes the one with this name.
    pub fn set_message(
        &mut self,
        name: Option<&str>,
        patch: Map<String, Json>,
    ) -> Result<(), Problems> {
        let mut all = self.messages()?;
        let place = match name {
            Some(name) => all.iter().position(|m| is(m, name)),
            None => {
                all.push(Value::Table(Table::new()));
                Some(all.len() - 1)
            }
        };
        let place = place.and_then(|i| all.get_mut(i));
        let Some(Value::Table(message)) = place else {
            return Err(wrong("this message does not exist any more"));
        };
        let host = |m: &Table| {
            let url = web_address(m.get("url")?.as_str()?)?;
            Some((url.host_str()?.to_owned(), url.port_or_known_default()))
        };
        let (old, named) = (host(message), patch.contains_key("token"));
        merge(message, patch)?;
        if old.is_some() && host(message) != old && !named && message.contains_key("token") {
            return Err(wrong(
                "enter the token again, because the address leads to another server",
            ));
        }
        self.table.insert("notify".into(), Value::Array(all));
        Ok(())
    }

    /// Messages about a group follow it to its new name. Tells whether there are any.
    pub fn rename_group(&mut self, old: &str, new: &str) -> Result<bool, Problems> {
        let mut all = self.messages()?;
        let mut found = false;
        let groups = all.iter_mut().filter_map(|m| m.get_mut("groups"));
        for group in groups.filter_map(Value::as_array_mut).flatten() {
            if group.as_str() == Some(old) {
                *group = new.into();
                found = true;
            }
        }
        if found {
            self.table.insert("notify".into(), Value::Array(all));
        }
        Ok(found)
    }

    pub fn remove_message(&mut self, name: &str) -> Result<(), Problems> {
        let mut all = self.messages()?;
        all.retain(|m| !is(m, name));
        self.table.insert("notify".into(), Value::Array(all));
        Ok(())
    }

    pub fn users(&self) -> Result<Vec<User>, Problems> {
        Ok(self.files.parse()?.api.user)
    }

    /// People who may log in. The first change copies those of `nvr.toml`.
    fn change_users(&mut self, change: impl FnOnce(&mut Vec<Value>)) -> Result<(), Problems> {
        let main: Table = read_toml(&self.files.main, "")?;
        let of = |t: &Table| t.get("api")?.get("user")?.as_array().cloned();
        let mut users = of(&self.table).or_else(|| of(&main)).unwrap_or_default();
        change(&mut users);
        let api = Table::from_iter([("user".to_owned(), Value::Array(users))]);
        self.table.insert("api".into(), api.into());
        Ok(())
    }

    /// Adds a user, or changes only what is given of a known one. Of the cameras,
    /// `Some(None)` stands for all.
    pub fn set_user(
        &mut self,
        name: &str,
        password_hash: Option<&str>,
        role: Option<Role>,
        cameras: Option<Option<&[String]>>,
    ) -> Result<(), Problems> {
        // Who may change everything sees everything.
        let all = role == Some(Role::Admin) || cameras == Some(None);
        let role = role.map(|r| match r {
            Role::Admin => "admin",
            Role::Viewer => "viewer",
        });
        let given = [("password_hash", password_hash), ("role", role)];
        let given = given
            .into_iter()
            .filter_map(|(k, v)| Some((k.to_owned(), Value::from(v?))));
        self.change_users(|users| {
            let place = users.iter().position(|u| is(u, name)).unwrap_or_else(|| {
                let new = Table::from_iter([("name".to_owned(), Value::from(name))]);
                users.push(new.into());
                users.len() - 1
            });
            if let Some(Value::Table(user)) = users.get_mut(place) {
                user.extend(given);
                if all {
                    user.remove("cameras");
                } else if let Some(Some(cameras)) = cameras {
                    user.insert("cameras".to_owned(), cameras.to_vec().into());
                }
            }
        })
    }

    /// Asks this person for codes made with the key from now on, or not any more.
    pub fn set_code_key(&mut self, name: &str, key: Option<&str>) -> Result<(), Problems> {
        self.change_users(|users| {
            let user = users.iter_mut().find(|u| is(u, name));
            if let Some(user) = user.and_then(Value::as_table_mut) {
                match key {
                    Some(key) => user.insert("code_key".to_owned(), key.into()),
                    None => user.remove("code_key"),
                };
            }
        })
    }

    pub fn remove_user(&mut self, name: &str) -> Result<(), Problems> {
        self.change_users(|users| users.retain(|u| !is(u, name)))
    }

    /// Checks everything and replaces the file. Other processes notice.
    pub fn save(&mut self) -> Result<Config, Problems> {
        let text = toml::to_string(&self.table).map_err(|_| wrong("this cannot be saved"))?;
        let mut files = self.files.clone();
        files.settings = Some(format!("{HEADER}\n{text}"));
        let config = files.parse()?;
        write_private(
            &files.settings_path,
            files.settings.as_deref().unwrap_or_default(),
        )
        .map_err(|e| wrong(format!("the settings cannot be saved: {e}")))?;
        self.files = files;
        Ok(config)
    }

    /// What counts where nothing is set.
    pub fn defaults() -> Json {
        let detect = Detect::default();
        json!({
            "storage": {
                "keep_days": "auto",
                "keep_motion_days": "auto",
                "keep_events_days": "auto",
                "before_event_s": crate::default_margin_s(),
                "after_event_s": crate::default_margin_s(),
                "min_free_gb": crate::default_min_free_gb(),
                "max_gb": null,
                "backup": true,
            },
            "detect": {
                "enabled": detect.enabled,
                "objects": detect.objects,
                "min_score": null,
                "min_scores": {},
                "fps": detect.fps,
                "motion_threshold": detect.motion_threshold,
                "min_size": detect.min_size,
                "keep_days": detect.keep_days,
            },
            "search": { "enabled": true },
            "describe": { "enabled": true, "server": null, "model": null },
            "recognise": { "plates": false, "faces": false, "pets": false },
            "mqtt": {
                "enabled": true,
                "server": null,
                "username": null,
                "password": null,
                "encrypted": false,
                "certificate": null,
                "topic": default_topic(),
                "discovery": true,
            },
            "copies": {
                "enabled": true,
                "url": null,
                "username": null,
                "password": null,
                "keep_days": crate::copies::default_keep_days(),
                "max_mbit": crate::copies::default_max_mbit(),
            },
        })
    }
}

fn is(user: &Value, name: &str) -> bool {
    user.get("name").and_then(Value::as_str) == Some(name)
}

/// The part of a configuration that is managed here.
fn managed(all: &Table) -> Table {
    let mut result = Table::new();
    for (section, keys) in MANAGED {
        let Some(Value::Table(from)) = all.get(section) else {
            continue;
        };
        let found = keys
            .iter()
            .filter_map(|k| Some(((*k).to_owned(), from.get(*k)?.clone())));
        let found: Table = found.collect();
        if !found.is_empty() {
            result.insert(section.into(), found.into());
        }
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{Object, Watch};

    fn start(more: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nvr.toml");
        let data = dir.path().display();
        let text = format!("[storage]\nrecordings='/r'\ndata='{data}'\n{more}");
        fs::write(&path, text).unwrap();
        (dir, path)
    }
    fn patch(value: Json) -> Map<String, Json> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn whoever_wants_no_copy_of_the_passwords_is_heard() {
        let (dir, path) = start("backup=false\n");
        // From a version that did not know of copies.
        fs::write(dir.path().join("settings.toml"), "[storage]\nkeep_days=3\n").unwrap();
        assert!(!Watch::start(&path).unwrap().0.storage.backup);
        let mut general = General::open(&path).unwrap();
        assert_eq!(general.values()["storage"]["backup"], false);
        let copies = |general: &mut General| general.save().unwrap().storage.backup;
        assert!(!copies(&mut general));
        assert!(!Watch::start(&path).unwrap().0.storage.backup);
        // The page can still switch them on.
        let on = json!({ "storage": { "backup": true } });
        general.change(patch(on)).unwrap();
        assert!(copies(&mut general));
        assert!(Watch::start(&path).unwrap().0.storage.backup);
    }

    #[test]
    fn a_change_replaces_what_the_main_file_says() {
        let (dir, path) = start(
            "keep_days=7\nmax_gb=100\n[detect]\nmodel='/m'\nobjects=['person']\n\
             [describe]\nserver='http://h:1'\n[[camera]]\nname='a'\nmain='rtsp://h/'\nsub='rtsp://h/2'\n",
        );
        let (config, mut watch) = Watch::start(&path).unwrap();
        assert_eq!(config.storage.keeping(None).all, Some(7.0));
        let mut general = General::open(&path).unwrap();
        general
            .change(patch(json!({
                "storage": { "keep_days": null, "keep_events_days": 30 },
                "describe": { "enabled": false },
            })))
            .unwrap();
        general.save().unwrap();

        let config = watch.changed().unwrap().unwrap();
        assert!(watch.changed().is_none());
        let keep = config.storage.keeping(None);
        assert_eq!((keep.all, keep.events), (None, Some(30.0)));
        // The rest was copied and what is not managed still comes from the main file.
        assert_eq!(config.storage.max_gb, Some(100.0));
        assert_eq!(config.detect.objects, [Object::Person]);
        assert_eq!(config.detect.model, Path::new("/m"));
        assert!(config.describe.is_none());
        assert_eq!(config.cameras.len(), 1);
        let values = General::open(&path).unwrap().values();
        assert_eq!(values["describe"]["server"], "http://h:1");
        assert_eq!(values["storage"].get("keep_days"), None);

        fs::remove_file(dir.path().join("settings.toml")).unwrap();
        let config = watch.changed().unwrap().unwrap();
        assert_eq!(config.storage.keeping(None).all, Some(7.0));
    }

    #[test]
    fn nothing_wrong_or_foreign_is_saved() {
        let (dir, path) = start("");
        for (wrong, part) in [
            (json!({"storage": {"recordings": "/etc"}}), "no setting"),
            (json!({"api": {"listen": "0.0.0.0:80"}}), "no settings"),
            (json!({"storage": {"keep_days": "often"}}), "days or"),
            (
                json!({"storage": {"keep_days": 0}}),
                "nothing would be kept",
            ),
            (json!({"storage": {"keep_events_days": -3}}), "greater than"),
            (json!({"detect": {"fps": 900}}), "fps"),
            (
                json!({"describe": {"server": "ftp://x"}}),
                "must be an address",
            ),
        ] {
            let mut general = General::open(&path).unwrap();
            let result = general.change(patch(wrong));
            let problems = result.and_then(|()| general.save().map(|_| ()));
            let problems = problems.unwrap_err().to_string();
            assert!(problems.contains(part), "{part} missing in {problems}");
            assert!(!dir.path().join("settings.toml").exists());
        }
    }

    #[test]
    fn users_are_managed_apart_from_the_rest() {
        let hash = |n: u8| format!("$argon2id${n}");
        let user = format!(
            "[api]\nlisten='0.0.0.0:80'\n[[api.user]]\nname='me'\npassword_hash='{}'\n",
            hash(1)
        );
        let (_dir, path) = start(&user);
        let mut general = General::open(&path).unwrap();
        assert!(!general.values().to_string().contains("argon"));
        general
            .change(patch(json!({"search": {"enabled": false}})))
            .unwrap();
        // Users still come from the main file.
        assert_eq!(general.save().unwrap().api.user.len(), 1);

        general.set_user("her", Some(&hash(2)), None, None).unwrap();
        general.set_user("me", Some(&hash(3)), None, None).unwrap();
        let config = general.save().unwrap();
        let hashes = config.api.user.iter().map(|u| u.password_hash.reveal());
        assert_eq!(hashes.collect::<Vec<_>>(), [&hash(3), &hash(2)]);
        assert_eq!(config.api.listen.port(), 80);
        assert!(!config.search.enabled);

        // Somebody who sees a part, then all of it, and then changes things.
        let some = ["gate".to_owned()];
        let viewer = Some(Role::Viewer);
        let seen = |g: &mut General| g.save().unwrap().api.user[1].cameras.clone();
        general
            .set_user("her", None, viewer, Some(Some(&some)))
            .unwrap();
        assert_eq!(seen(&mut general), Some(some.to_vec()));
        general.set_user("her", Some(&hash(4)), None, None).unwrap();
        assert_eq!(
            seen(&mut general),
            Some(some.to_vec()),
            "only a new password"
        );
        general.set_user("her", None, None, Some(None)).unwrap();
        assert_eq!(seen(&mut general), None);
        general
            .set_user("her", None, None, Some(Some(&some)))
            .unwrap();
        general
            .set_user("her", None, Some(Role::Admin), None)
            .unwrap();
        assert_eq!(seen(&mut general), None);
        general
            .set_user("her", None, None, Some(Some(&some)))
            .unwrap();
        let problems = general.save().map(|_| ()).unwrap_err().to_string();
        assert!(problems.contains("sees all cameras"), "{problems}");
        general.set_user("her", None, viewer, None).unwrap();
        let kept = seen(&mut general);
        assert_eq!(kept, Some(some.to_vec()), "the list itself stays");

        general.remove_user("her").unwrap();
        assert_eq!(general.save().unwrap().api.user.len(), 1);
        // Otherwise everybody could come in from the network.
        general.remove_user("me").unwrap();
        let problems = general.save().map(|_| ()).unwrap_err().to_string();
        assert!(problems.contains("needs a login"), "{problems}");
        let left = General::open(&path).unwrap().users().unwrap();
        assert_eq!((left.len(), left[0].name.as_str()), (1, "me"));
        assert_eq!(left[0].role, Role::Admin);
    }

    #[test]
    fn whom_to_tell_is_set_without_showing_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nvr.toml");
        let text = format!(
            "[storage]\nrecordings = {0:?}\ndata = {0:?}\n[[notify]]\nname = \"old\"\nurl = \"https://ntfy.sh/hunter2\"\n",
            dir.path()
        );
        std::fs::write(&path, text).unwrap();
        let patch = |v: Json| v.as_object().cloned().unwrap();
        let mut general = General::open(&path).unwrap();
        let new = json!({ "name": "home", "url": "https://ha.local/hook/hunter3", "token": "hunter4", "format": "json", "objects": ["person"] });
        general.set_message(None, patch(new)).unwrap();
        let config = general.save().unwrap();
        assert_eq!(config.notify.len(), 2);
        assert_eq!(
            config.notify[1].url.reveal(),
            "https://ha.local/hook/hunter3"
        );
        let views = general.views().unwrap();
        assert!(!views.to_string().contains("hunter"), "{views}");
        assert_eq!(views[1]["host"], "ha.local");
        assert_eq!(views[1]["token"], true);

        // The token goes nowhere else without being entered again.
        let moved = json!({ "url": "https://evil.example/x" });
        let error = general.set_message(Some("home"), patch(moved)).unwrap_err();
        assert!(error.to_string().contains("token again"));
        let mut general = General::open(&path).unwrap();
        general
            .set_message(Some("home"), patch(json!({ "enabled": false })))
            .unwrap();
        general.remove_message("old").unwrap();
        assert!(!general.rename_group("Inside", "House").unwrap());
        let about = json!({ "groups": ["Inside", "Yard"], "alarm": true });
        general.set_message(Some("home"), patch(about)).unwrap();
        assert!(general.rename_group("Inside", "House").unwrap());
        let config = general.save().unwrap();
        assert_eq!(config.notify.len(), 1);
        assert!(!config.notify[0].enabled);
        assert_eq!(config.notify[0].groups, ["House", "Yard"]);

        let mqtt =
            json!({ "mqtt": { "server": "ha.local", "username": "me", "password": "hunter5" } });
        general.change(patch(mqtt)).unwrap();
        assert_eq!(general.save().unwrap().mqtt.unwrap().topic, "ninelives");
        assert_eq!(general.values()["mqtt"]["password"], true);
        let moved = json!({ "mqtt": { "server": "evil.example" } });
        let error = general.change(patch(moved)).unwrap_err();
        assert!(error.to_string().contains("password of MQTT again"));
        // Encrypting it needs no password, going back does.
        let encrypt = |on: bool| patch(json!({ "mqtt": { "encrypted": on } }));
        let mut general = General::open(&path).unwrap();
        general.change(encrypt(true)).unwrap();
        assert!(general.save().unwrap().mqtt.unwrap().encrypted);
        let error = general.change(encrypt(false)).unwrap_err();
        assert!(error.to_string().contains("sent in clear"), "{error}");
        let other = "-----BEGIN CERTIFICATE-----\nAAEC\n-----END CERTIFICATE-----\n";
        let mut general = General::open(&path).unwrap();
        let swap = json!({ "mqtt": { "certificate": other } });
        let error = general.change(patch(swap)).unwrap_err();
        assert!(error.to_string().contains("another certificate"), "{error}");
        let mut general = General::open(&path).unwrap();
        let renewed = json!({ "mqtt": { "certificate": other, "password": "hunter6" } });
        general.change(patch(renewed)).unwrap();
        general.save().unwrap();

        let mut general = General::open(&path).unwrap();
        let copies = json!({ "copies": { "url": "https://nas/dav", "username": "me", "password": "hunter7" } });
        general.change(patch(copies)).unwrap();
        assert!(general.save().unwrap().copies.is_some());
        assert_eq!(general.values()["copies"]["password"], true);
        // Another folder there is no other server, but without encryption it is.
        let folder = json!({ "copies": { "url": "https://nas/dav/cameras" } });
        general.change(patch(folder)).unwrap();
        general.save().unwrap();
        let open = json!({ "copies": { "url": "http://nas/dav/cameras" } });
        let error = general.change(patch(open)).unwrap_err();
        assert!(error.to_string().contains("password of the copies again"));

        let mut general = General::open(&path).unwrap();
        assert!(general.save().unwrap().alive.is_none());
        let alive = json!({ "alive": { "url": "https://hc-ping.com/hunter6" } });
        general.change(patch(alive)).unwrap();
        assert!(general.save().unwrap().alive.is_some());
        assert_eq!(general.values()["alive"], json!({ "host": "hc-ping.com" }));
        let off = json!({ "alive": { "enabled": false } });
        general.change(patch(off)).unwrap();
        assert!(general.save().unwrap().alive.is_none());
        let bad = json!({ "alive": { "enabled": true, "url": "hc-ping.com/hunter6" } });
        general.change(patch(bad)).unwrap();
        let problems = general.save().map(|_| ()).unwrap_err().to_string();
        assert!(problems.contains("alive: url must be"), "{problems}");
        assert!(!problems.contains("hunter"), "{problems}");
        general
            .change(patch(json!({ "alive": { "url": null } })))
            .unwrap();
        assert!(
            general.save().unwrap().alive.is_none(),
            "without an address"
        );
    }
}
