//! Keys with which other programs may ask, instead of the password of a person.
//!
//! A key can do less than a person: it adds bookmarks, and if somebody allows it, it
//! reads what a person may see who only watches, or switches between home and away. It
//! never changes settings.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::{Extension, Json};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::log::Told;
use crate::login::{Sight, digest, random};
use crate::settings::{Refusal, internal, refuse};
use crate::{Shared, now_ms};

const MOST_KEYS: usize = 50;
const LONGEST_NAME: usize = 60;
/// The disk does not have to know every single use.
const REMEMBER_MS: i64 = 3_600_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Key {
    pub name: String,
    /// The key itself is shown once and not kept.
    digest: String,
    reads: bool,
    /// Between home and away. Keys from before did not know this.
    #[serde(default)]
    switches: bool,
    /// All if it is missing.
    cameras: Option<Vec<String>>,
    made_ms: i64,
    used_ms: Option<i64>,
}

impl Key {
    pub fn sight(&self) -> Sight {
        Sight::only(self.cameras.clone())
    }

    /// Everything new is forbidden until it is listed here.
    pub fn may(&self, method: &Method, path: &str) -> bool {
        match *method {
            // It is the same for all cameras, so a key for some of them does not read it.
            Method::GET | Method::HEAD if path == "/api/mode" => {
                self.switches || self.reads && self.cameras.is_none()
            }
            Method::PUT => self.switches && path == "/api/mode",
            // Asking for the positions of a camera logs in there, and a wrong login counts.
            Method::GET | Method::HEAD => {
                self.reads
                    && !path.starts_with("/api/settings")
                    // Those of a person whose login came beside the key.
                    && !path.starts_with("/api/passkeys")
                    && !path.ends_with("/turn")
            }
            Method::POST => path == "/api/bookmarks",
            _ => false,
        }
    }

    fn shown(&self) -> Value {
        json!({
            "name": self.name,
            "reads": self.reads,
            "switches": self.switches,
            "cameras": self.cameras,
            "made_ms": self.made_ms,
            "used_ms": self.used_ms,
        })
    }
}

/// What a request brings.
pub enum Sent {
    /// No key of ours. It may still have a login.
    Nothing,
    /// One that was removed or never existed.
    Unknown,
    Known(Key),
}

#[derive(Default)]
struct List {
    keys: Vec<Key>,
    saved_ms: i64,
}

pub struct Keys {
    path: PathBuf,
    list: Mutex<List>,
    /// Held while the disk is busy.
    writing: Mutex<()>,
}

fn prefix() -> String {
    format!("{}_", config::APP_NAME)
}

/// Many programs know only names and passwords, so a key may stand there as the
/// password. Other things in this place, such as what a proxy for logins adds, are not
/// ours.
fn sent(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, rest) = value.split_once(' ')?;
    let key = match scheme.to_ascii_lowercase().as_str() {
        "bearer" => rest.trim().to_owned(),
        "basic" => {
            let both = String::from_utf8(BASE64_STANDARD.decode(rest.trim()).ok()?).ok()?;
            both.split_once(':')?.1.to_owned()
        }
        _ => return None,
    };
    key.starts_with(&prefix()).then_some(key)
}

impl Keys {
    pub fn new(path: PathBuf) -> Self {
        let keys = match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                warn!("cannot read the keys of other programs, none of them is let in: {e}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self {
            path,
            list: Mutex::new(List { keys, saved_ms: 0 }),
            writing: Mutex::default(),
        }
    }

    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whose key came with a request.
    pub fn of(&self, headers: &HeaderMap) -> Sent {
        let Some(key) = sent(headers) else {
            return Sent::Nothing;
        };
        let digest = digest(&key);
        let list = self.list();
        let known = list.keys.iter().find(|k| k.digest == digest);
        known.map_or(Sent::Unknown, |k| Sent::Known(k.clone()))
    }

    /// Notes that a key was used. Now and then the disk learns it as well.
    pub fn used(self: &Arc<Self>, name: &str) {
        let now = now_ms();
        let mut list = self.list();
        if let Some(key) = list.keys.iter_mut().find(|k| k.name == name) {
            key.used_ms = Some(now);
        }
        if (now - list.saved_ms).abs() < REMEMBER_MS {
            return;
        }
        list.saved_ms = now;
        drop(list);
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(e) = this.save() {
                warn!("cannot remember which keys were used: {e}");
            }
        });
    }

    fn save(&self) -> std::io::Result<()> {
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let text = json!(self.list().keys).to_string();
        config::write_private(&self.path, &text)
    }

    /// Changes the list on the disk first, so that nobody relies on what is not kept.
    fn change<R>(
        &self,
        work: impl FnOnce(&mut Vec<Key>) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut keys = self.list().keys.clone();
        let result = work(&mut keys)?;
        config::write_private(&self.path, &json!(keys).to_string()).map_err(|e| {
            warn!("cannot write the keys of other programs: {e}");
            Refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                vec!["the key cannot be saved".into()],
            )
        })?;
        self.list().keys = keys;
        Ok(result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    name: String,
    #[serde(default)]
    reads: bool,
    #[serde(default)]
    switches: bool,
    cameras: Option<Vec<String>>,
}

pub async fn list(State(app): State<Shared>) -> Json<Value> {
    let list = app.keys.list();
    let keys: Vec<_> = list.keys.iter().map(Key::shown).collect();
    Json(json!({ "keys": keys }))
}

/// The only answer that contains the key.
pub async fn create(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Json(wanted): Json<Wanted>,
) -> Result<Json<Value>, Refusal> {
    let words: Vec<_> = wanted.name.split_whitespace().collect();
    let name = words.join(" ");
    if !(1..=LONGEST_NAME).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(refuse("a name has 1 to 60 characters"));
    }
    if let Some(cameras) = &wanted.cameras {
        if cameras.is_empty() {
            return Err(refuse("choose at least one camera"));
        }
        let known = app.cameras();
        if cameras.iter().any(|c| known.iter().all(|k| k.name != *c)) {
            return Err(refuse("there is no such camera"));
        }
    }
    let secret = random().map_err(|_| internal())?;
    let secret = format!("{}{secret}", prefix());
    let key = Key {
        name,
        digest: digest(&secret),
        reads: wanted.reads,
        switches: wanted.switches,
        cameras: wanted.cameras,
        made_ms: now_ms(),
        used_ms: None,
    };
    let (keys, new) = (app.keys.clone(), key.clone());
    let add = move || {
        keys.change(|keys| {
            if keys
                .iter()
                .any(|k| k.name.to_lowercase() == new.name.to_lowercase())
            {
                return Err(refuse("there is a key with this name already"));
            }
            if keys.len() >= MOST_KEYS {
                return Err(refuse("these are too many keys"));
            }
            keys.push(new);
            Ok(())
        })
    };
    tokio::task::spawn_blocking(add)
        .await
        .map_err(|_| internal())??;
    info!("a key for the program {:?} was added", key.name);
    told.about(&key.name);
    let mut answer = key.shown();
    answer["key"] = json!(secret);
    Ok(Json(answer))
}

pub async fn remove(
    State(app): State<Shared>,
    Path(name): Path<String>,
) -> Result<Json<Value>, Refusal> {
    let (keys, gone) = (app.keys.clone(), name.clone());
    let remove = move || {
        keys.change(|keys| {
            let before = keys.len();
            keys.retain(|k| k.name != gone);
            if keys.len() == before {
                let text = "there is no key with this name";
                return Err(Refusal(StatusCode::NOT_FOUND, vec![text.into()]));
            }
            Ok(())
        })
    };
    tokio::task::spawn_blocking(remove)
        .await
        .map_err(|_| internal())??;
    info!("the key of the program {name:?} was removed");
    Ok(Json(json!({})))
}
