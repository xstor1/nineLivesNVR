//! Users, sessions and the rules for who may talk to the server.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow};
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::http::{HeaderMap, header};
use base64::prelude::{BASE64_STANDARD, Engine};
use config::{Passkey, Role, Secret, User};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tracing::warn;

use crate::code::{Checked, Tried};
use crate::now_ms;

const LIFETIME: Duration = Duration::from_secs(30 * 86_400);
const MAX_SESSIONS: usize = 1000;
const COOKIE: &str = "session";

pub fn hash_password(password: &str) -> Result<String> {
    let hash = Argon2::default().hash_password(password.as_bytes());
    Ok(hash
        .map_err(|e| anyhow!("cannot hash the password: {e}"))?
        .to_string())
}

fn matches(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

/// The way back is not possible. Enough for what cannot be guessed anyway, such as
/// tokens and hashes of passwords. Passwords themselves need [`hash_password`].
pub fn digest(text: &str) -> String {
    let bytes = Sha256::digest(text.as_bytes());
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Serialize, Deserialize)]
struct Session {
    user: String,
    /// Digest of the hash of the password with which it began, and of the key for codes.
    password: String,
    expires_ms: i64,
    /// The id of the passkey with which it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passkey: Option<String>,
}

impl Session {
    /// Whether the passkey is still there, if one was needed.
    fn may_stay(&self, users: &[User]) -> bool {
        let Some(id) = &self.passkey else { return true };
        let mut of = users.iter().filter(|u| u.name == self.user);
        of.any(|u| u.passkeys.iter().any(|k| k.id == *id))
    }
}

/// By the digest of the token, so that the file lets nobody in who reads it.
type Sessions = HashMap<String, Session>;

fn password_of(users: &[User], name: &str) -> Option<String> {
    let user = users.iter().find(|u| u.name == name)?;
    let password = user.password_hash.reveal();
    // Without a key it stays what it was before there were any.
    Some(match &user.code_key {
        Some(key) => digest(&format!("{password} {}", key.reveal())),
        None => digest(password),
    })
}

/// Those that still hold. The people or their passwords may have been changed
/// while nothing was running.
fn read(path: &Path, users: &[User]) -> Sessions {
    let text = std::fs::read(path).ok();
    let sessions = text.and_then(|text| serde_json::from_slice(&text).ok());
    let mut sessions: Sessions = sessions.unwrap_or_default();
    let now = now_ms();
    sessions.retain(|_, s| {
        s.expires_ms > now
            && password_of(users, &s.user).as_ref() == Some(&s.password)
            && s.may_stay(users)
    });
    sessions
}

/// Which cameras somebody may see.
#[derive(Debug, Clone, PartialEq)]
pub struct Sight(Option<Vec<String>>);

impl Sight {
    /// `None` stands for all.
    pub fn only(cameras: Option<Vec<String>>) -> Self {
        Self(cameras)
    }
    pub fn all(&self) -> bool {
        self.0.is_none()
    }
    pub fn sees(&self, camera: &str) -> bool {
        self.0
            .as_ref()
            .is_none_or(|some| some.iter().any(|c| c == camera))
    }
    /// The cameras to look for if these are wanted. An empty list stands for all in
    /// both, so when nothing is left there is a name that no camera can have.
    pub fn of(&self, wanted: Vec<String>) -> Vec<String> {
        let Some(some) = &self.0 else {
            return wanted;
        };
        let mut left = some.clone();
        left.retain(|c| wanted.is_empty() || wanted.contains(c));
        if left.is_empty() {
            left.push(String::new());
        }
        left
    }
}

pub struct Logins {
    users: Mutex<Vec<User>>,
    /// Checked for unknown users, so that the time does not reveal them.
    decoy: String,
    secure: bool,
    sessions: Mutex<Sessions>,
    codes: Mutex<Tried>,
    /// Where they outlive a restart.
    path: PathBuf,
    /// Held while the disk is busy.
    writing: Mutex<()>,
}

/// Nobody can guess it.
pub fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Logins {
    pub fn new(users: Vec<User>, https: bool, path: PathBuf) -> Result<Self> {
        Ok(Self {
            decoy: hash_password("nobody")?,
            secure: https,
            sessions: Mutex::new(read(&path, &users)),
            users: Mutex::new(users),
            codes: Mutex::default(),
            path,
            writing: Mutex::default(),
        })
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// If it fails, everybody has to log in again after a restart.
    fn save(&self) {
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let text = json!(*self.sessions()).to_string();
        if let Err(e) = config::write_private(&self.path, &text) {
            warn!("cannot remember who is logged in: {e}");
            // An old file would bring back somebody who has logged out.
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn users(&self) -> MutexGuard<'_, Vec<User>> {
        self.users.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the people who may log in. Who was removed or got another
    /// password is logged out everywhere, except where the change was made. Without its
    /// passkey a login ends there as well.
    pub fn set_users(&self, users: Vec<User>, here: Option<&HeaderMap>) {
        self.users().clone_from(&users);
        let here = here.and_then(token).map(digest);
        let mut changed = false;
        self.sessions().retain(|token, s| {
            if !s.may_stay(&users) {
                changed = true;
                return false;
            }
            let now = password_of(&users, &s.user);
            if now.as_ref() == Some(&s.password) {
                return true;
            }
            changed = true;
            let Some(now) = now.filter(|_| Some(token) == here.as_ref()) else {
                return false;
            };
            s.password = now;
            true
        });
        if changed {
            self.save();
        }
    }

    pub fn required(&self) -> bool {
        !self.users().is_empty()
    }

    pub fn knows(&self, name: &str) -> bool {
        self.users().iter().any(|u| u.name == name)
    }

    pub fn passkeys(&self, name: &str) -> Vec<Passkey> {
        let users = self.users();
        let user = users.iter().find(|u| u.name == name);
        user.map(|u| u.passkeys.clone()).unwrap_or_default()
    }

    /// Whether the page has to offer them.
    pub fn any_passkeys(&self) -> bool {
        self.users().iter().any(|u| !u.passkeys.is_empty())
    }

    /// The person with this passkey.
    pub fn whose(&self, id: &str) -> Option<(String, Passkey)> {
        let users = self.users();
        users.iter().find_map(|u| {
            let key = u.passkeys.iter().find(|k| k.id == id)?;
            Some((u.name.clone(), key.clone()))
        })
    }

    /// Takes a noticeable part of a second on purpose.
    pub fn check(&self, name: &str, password: &str, code: Option<&str>) -> Checked {
        let known = self.users().iter().find(|u| u.name == name).cloned();
        let hash = known.as_ref().map(|u| u.password_hash.reveal());
        let right = matches(password, hash.unwrap_or(&self.decoy));
        let Some(user) = known.filter(|_| right) else {
            return Checked::Wrong;
        };
        match (&user.code_key, code) {
            (None, _) => Checked::Right,
            (Some(_), None) => Checked::NeedsCode,
            (Some(key), Some(code)) => {
                let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
                codes.check(name, key, code, now_ms())
            }
        }
    }

    #[cfg(test)]
    pub fn open(&self, user: &str) -> Result<String> {
        self.open_as(user, self.proof(user).as_ref())
    }

    /// What somebody needs to log in now, to notice if that changes during a login.
    pub fn proof(&self, user: &str) -> Option<String> {
        password_of(&self.users(), user)
    }

    /// Creates a session and returns the cookie to set. The proof is from before the
    /// password was checked.
    pub fn open_as(&self, user: &str, proof: Option<&String>) -> Result<String> {
        self.begin(user, proof, None)
    }

    /// The same for somebody who has shown this passkey.
    pub fn open_with(&self, user: &str, passkey: &str) -> Result<String> {
        self.begin(user, self.proof(user).as_ref(), Some(passkey.to_owned()))
    }

    fn begin(&self, user: &str, proof: Option<&String>, passkey: Option<String>) -> Result<String> {
        let token = random()?;
        let now = now_ms();
        let expires_ms = now.saturating_add(i64::try_from(LIFETIME.as_millis())?);
        {
            // Held first: whoever changes the people looks through the sessions
            // afterwards, and finds this one or has changed them before.
            let mut sessions = self.sessions();
            let password = self.proof(user).filter(|now| Some(now) == proof);
            let session = Session {
                user: user.into(),
                password: password.ok_or_else(|| anyhow!("the person was changed or removed"))?,
                expires_ms,
                passkey,
            };
            if !session.may_stay(&self.users()) {
                return Err(anyhow!("the passkey was removed"));
            }
            sessions.retain(|_, s| s.expires_ms > now);
            if sessions.len() >= MAX_SESSIONS {
                let oldest = sessions.iter().min_by_key(|(_, s)| s.expires_ms);
                if let Some(token) = oldest.map(|(t, _)| t.clone()) {
                    sessions.remove(&token);
                }
            }
            sessions.insert(digest(&token), session);
        }
        self.save();
        Ok(self.cookie(&token, LIFETIME.as_secs()))
    }

    fn cookie(&self, token: &str, seconds: u64) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{secure}")
    }

    pub fn user(&self, headers: &HeaderMap) -> Option<String> {
        let token = digest(token(headers)?);
        let sessions = self.sessions();
        let session = sessions.get(&token)?;
        (session.expires_ms > now_ms()).then(|| session.user.clone())
    }

    /// What the sender of a request may see.
    pub fn sight(&self, headers: &HeaderMap) -> Sight {
        if !self.required() {
            return Sight(None);
        }
        self.sight_of(self.user(headers).as_deref())
    }

    /// Who is not known sees nothing.
    pub fn sight_of(&self, name: Option<&str>) -> Sight {
        let users = self.users();
        let user = users.iter().find(|u| Some(u.name.as_str()) == name);
        Sight(user.map_or(Some(Vec::new()), |u| u.cameras.clone()))
    }

    /// Whether this person may only watch.
    pub fn only_watches(&self, headers: &HeaderMap) -> bool {
        let Some(name) = self.user(headers) else {
            return false;
        };
        let users = self.users();
        users
            .iter()
            .any(|u| u.name == name && u.role == Role::Viewer)
    }

    /// Ends the session and returns a cookie that clears it in the browser.
    pub fn close(&self, headers: &HeaderMap) -> String {
        let known = token(headers).and_then(|t| self.sessions().remove(&digest(t)));
        if known.is_some() {
            self.save();
        }
        self.cookie("", 0)
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// Name and password sent by programs with every request (RFC 7617).
pub fn basic(headers: &HeaderMap) -> Option<(String, Secret)> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, data) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let bytes = BASE64_STANDARD.decode(data.trim()).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (name, password) = text.split_once(':')?;
    Some((name.into(), Secret::new(password)))
}

/// `host[:port]` without the port.
fn hostname(host: &str) -> &str {
    if host.starts_with('[') {
        return host.split_inclusive(']').next().unwrap_or(host);
    }
    host.split(':').next().unwrap_or(host)
}

/// Decides about a request before anything else looks at it.
///
/// Browsers send requests on behalf of any page they show. A foreign page must
/// neither use the login of the viewer (`Origin`) nor reach a server without
/// logins through a name that points to localhost (`Host`).
pub fn acceptable(headers: &HeaderMap, login_required: bool) -> bool {
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let Some(host) = text(header::HOST) else {
        return false;
    };
    if !login_required && !matches!(hostname(host), "localhost" | "127.0.0.1" | "[::1]") {
        return false;
    }
    match headers.get(header::ORIGIN) {
        None => true,
        Some(_) => text(header::ORIGIN)
            .and_then(|o| o.split_once("://"))
            .is_some_and(|(_, origin)| origin == host),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::Secret;

    fn headers(list: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in list {
            let name: header::HeaderName = name.parse().unwrap();
            map.append(name, value.parse().unwrap());
        }
        map
    }

    fn eva(password: &str) -> User {
        User {
            name: "eva".into(),
            password_hash: Secret::new(hash_password(password).unwrap()),
            role: Role::Admin,
            cameras: None,
            code_key: None,
            passkeys: Vec::new(),
        }
    }

    /// Nothing can be written there, which must not matter.
    fn logins() -> Logins {
        let nowhere = "/proc/nowhere/sessions.json".into();
        Logins::new(vec![eva("správné heslo")], true, nowhere).unwrap()
    }

    fn sent_by_browser(cookie: &str) -> HeaderMap {
        headers(&[("cookie", cookie.split(';').next().unwrap())])
    }

    #[test]
    fn logins_outlive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sessions.json");
        let users = vec![eva("správné heslo")];
        let start = || Logins::new(users.clone(), true, file.clone()).unwrap();

        let before = start();
        let phone = sent_by_browser(&before.open("eva").unwrap());
        let tablet = sent_by_browser(&before.open("eva").unwrap());
        drop(before);
        let after = start();
        assert_eq!(after.user(&phone).as_deref(), Some("eva"));
        assert_eq!(after.user(&tablet).as_deref(), Some("eva"));
        after.close(&phone);
        let later = start();
        assert!(later.user(&phone).is_none() && later.user(&tablet).is_some());

        // Whoever reads the file cannot log in with it.
        let text = std::fs::read_to_string(&file).unwrap();
        let sent = token(&tablet).unwrap();
        assert!(!text.contains(sent) && !text.contains("argon2"), "{text}");
        let known: serde_json::Value = serde_json::from_str(&text).unwrap();
        for name in known.as_object().unwrap().keys() {
            let guess = headers(&[("cookie", &format!("session={name}"))]);
            assert!(later.user(&guess).is_none());
        }
    }

    #[test]
    fn a_restart_lets_nobody_in_who_should_be_out() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sessions.json");
        let users = vec![eva("správné heslo")];
        let start = |users: &[User]| Logins::new(users.to_vec(), true, file.clone()).unwrap();
        let phone = sent_by_browser(&start(&users).open("eva").unwrap());
        assert!(start(&users).user(&phone).is_some());
        let text = std::fs::read_to_string(&file).unwrap();

        // Her password was changed by hand while nothing was running.
        assert!(start(&[eva("jiné heslo")]).user(&phone).is_none());
        // She was removed.
        assert!(start(&[]).user(&phone).is_none());
        // It was too long ago.
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        for session in old.as_object_mut().unwrap().values_mut() {
            session["expires_ms"] = 1.into();
        }
        std::fs::write(&file, old.to_string()).unwrap();
        assert!(start(&users).user(&phone).is_none());
        // The file is damaged, so everybody has to log in again.
        std::fs::write(&file, &text[..text.len() / 2]).unwrap();
        assert!(start(&users).user(&phone).is_none());
    }

    #[test]
    fn a_login_under_way_does_not_outlive_a_change() {
        let l = logins();
        let proof = l.proof("eva");
        l.set_users(vec![eva("jiné heslo")], None);
        assert!(l.open_as("eva", proof.as_ref()).is_err());
        assert!(l.open_as("eva", l.proof("eva").as_ref()).is_ok());
        assert!(l.open_as("adam", l.proof("adam").as_ref()).is_err());
    }

    #[test]
    fn only_the_right_password_opens() {
        let l = logins();
        assert_eq!(l.check("eva", "správné heslo", None), Checked::Right);
        assert_eq!(l.check("eva", "nobody", None), Checked::Wrong);
        assert_eq!(l.check("adam", "nobody", None), Checked::Wrong);
        assert_eq!(l.check("", "", None), Checked::Wrong);
    }

    #[test]
    fn a_new_password_ends_sessions_elsewhere() {
        let l = logins();
        let session = |name| {
            let cookie = l.open(name).unwrap();
            headers(&[("cookie", cookie.split(';').next().unwrap())])
        };
        let (here, elsewhere) = (session("eva"), session("eva"));
        let users = vec![eva("jiné heslo")];
        l.set_users(users.clone(), Some(&here));
        assert!(l.user(&here).is_some() && l.user(&elsewhere).is_none());
        assert_eq!(l.check("eva", "jiné heslo", None), Checked::Right);
        assert_eq!(l.check("eva", "správné heslo", None), Checked::Wrong);
        // Nothing changes when the same comes again from the file.
        l.set_users(users, None);
        assert!(l.user(&here).is_some());
        l.set_users(Vec::new(), Some(&here));
        assert!(l.user(&here).is_none() && !l.required());
    }

    #[test]
    fn sessions_live_until_logout() {
        let l = logins();
        let cookie = l.open("eva").unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        assert!(cookie.ends_with("Secure"));
        let sent = format!("theme=dark; {}", cookie.split(';').next().unwrap());
        let h = headers(&[("cookie", &sent)]);
        assert_eq!(l.user(&h).as_deref(), Some("eva"));
        l.close(&h);
        assert_eq!(l.user(&h), None);
        assert_eq!(l.user(&headers(&[("cookie", "session=")])), None);
        assert_eq!(l.user(&headers(&[])), None);
    }

    #[test]
    fn number_of_sessions_is_limited() {
        let l = logins();
        for _ in 0..MAX_SESSIONS + 5 {
            l.open("eva").unwrap();
        }
        assert_eq!(l.sessions.lock().unwrap().len(), MAX_SESSIONS);
    }

    #[test]
    fn without_logins_only_local_names_work() {
        for (host, ok) in [
            ("localhost:8080", true),
            ("127.0.0.1:8080", true),
            ("[::1]:8080", true),
            ("evil.example", false),
            ("localhost.evil.example", false),
            ("192.168.1.5:8080", false),
        ] {
            assert_eq!(acceptable(&headers(&[("host", host)]), false), ok, "{host}");
            assert!(acceptable(&headers(&[("host", host)]), true));
        }
        assert!(!acceptable(&headers(&[]), true));
    }

    #[test]
    fn foreign_pages_are_refused() {
        let check = |origin| {
            let h = headers(&[("host", "nvr.local:8080"), ("origin", origin)]);
            acceptable(&h, true)
        };
        assert!(check("http://nvr.local:8080"));
        assert!(!check("http://evil.example"));
        assert!(!check("http://nvr.local:9999"));
        assert!(!check("null"));
    }
}
