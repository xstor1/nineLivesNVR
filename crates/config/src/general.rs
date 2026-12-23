//! Settings for the whole program that people change on the web.
//!
//! Like cameras, they are written to a file among the data, `settings.toml`.
//! While it exists, the settings listed here do not count in `nvr.toml`.
//! Addresses and directories can only be set there.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};
use toml::{Table, Value};

use crate::cameras::{merge, write_private, wrong};
use crate::{Config, Detect, Object, Problems, RawConfig, Storage, read_toml};

const HEADER: &str = "\
# Written by the web pages. While this file exists, the same settings in
# nvr.toml do not count.
";

const MANAGED: [(&str, &[&str]); 4] = [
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
            "keep_days",
        ],
    ),
    ("search", &["enabled"]),
    ("describe", &["enabled", "server", "model"]),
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
        let read = |path: &Path| {
            fs::read_to_string(path)
                .map_err(|e| wrong(format!("cannot read {}: {e}", path.display())))
        };
        let main = read(path)?;
        let storage = read_toml::<RawConfig>(&main, "")?.storage;
        let (cameras_path, settings_path) = (storage.cameras_file(), storage.settings_file());
        let if_there = |path: &Path| path.exists().then(|| read(path)).transpose();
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
        for key in keys {
            place.remove(*key);
        }
    }
    for (section, content) in own {
        let place = all
            .entry(section.clone())
            .or_insert_with(|| Value::Table(Table::new()));
        match (place, content) {
            (Value::Table(place), Value::Table(content)) => place.extend(content),
            _ => {
                return Err(wrong(format!(
                    "settings.toml: [{section}] is not a section"
                )));
            }
        }
    }
    // Without a server there is nobody to ask.
    let asked = |d: &Value| d.get("server").is_some();
    if !all.get("describe").is_some_and(asked) {
        all.remove("describe");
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
            Some(own) => read_toml(own, "settings.toml, ")?,
            None => managed(&read_toml(&files.main, "")?),
        };
        Ok(Self { files, table })
    }

    /// What is set, without what is only a default.
    pub fn values(&self) -> Json {
        serde_json::to_value(managed(&self.table)).unwrap_or_default()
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
        merge(&mut self.table, patch)
    }

    pub fn users(&self) -> Result<Vec<String>, Problems> {
        let config = self.files.parse()?;
        Ok(config.api.user.into_iter().map(|u| u.name).collect())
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

    /// Adds a user or gives a known one another password.
    pub fn set_user(&mut self, name: &str, password_hash: &str) -> Result<(), Problems> {
        let entries = [("name", name), ("password_hash", password_hash)];
        let entries = entries.map(|(k, v)| (k.to_owned(), Value::from(v)));
        let user = Value::Table(Table::from_iter(entries));
        self.change_users(|users| match users.iter_mut().find(|u| is(u, name)) {
            Some(known) => *known = user,
            None => users.push(user),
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
            },
            "detect": {
                "enabled": detect.enabled,
                "objects": Object::ALL,
                "min_score": null,
                "min_scores": {},
                "fps": detect.fps,
                "motion_threshold": detect.motion_threshold,
                "keep_days": detect.keep_days,
            },
            "search": { "enabled": true },
            "describe": { "enabled": true, "server": null, "model": null },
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
    use crate::Watch;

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

        general.set_user("her", &hash(2)).unwrap();
        general.set_user("me", &hash(3)).unwrap();
        let config = general.save().unwrap();
        let hashes = config.api.user.iter().map(|u| u.password_hash.reveal());
        assert_eq!(hashes.collect::<Vec<_>>(), [&hash(3), &hash(2)]);
        assert_eq!(config.api.listen.port(), 80);
        assert!(!config.search.enabled);

        general.remove_user("her").unwrap();
        assert_eq!(general.save().unwrap().api.user.len(), 1);
        // Otherwise everybody could come in from the network.
        general.remove_user("me").unwrap();
        let problems = general.save().map(|_| ()).unwrap_err().to_string();
        assert!(problems.contains("needs a login"), "{problems}");
        assert_eq!(General::open(&path).unwrap().users().unwrap(), ["me"]);
    }
}
