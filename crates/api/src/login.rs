//! Users, sessions and the rules for who may talk to the server.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::http::{HeaderMap, header};
use base64::prelude::{BASE64_STANDARD, Engine};
use config::{Role, Secret, User};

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

struct Session {
    user: String,
    expires: Instant,
}

/// Which cameras somebody may see.
#[derive(Debug, Clone, PartialEq)]
pub struct Sight(Option<Vec<String>>);

impl Sight {
    pub fn all(&self) -> bool {
        self.0.is_none()
    }
    /// `None` stands for all.
    pub fn cameras(&self) -> Option<&[String]> {
        self.0.as_deref()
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
    sessions: Mutex<HashMap<String, Session>>,
}

impl Logins {
    pub fn new(users: Vec<User>, https: bool, _path: std::path::PathBuf) -> Result<Self> {
        Ok(Self {
            decoy: hash_password("nobody")?,
            users: Mutex::new(users),
            secure: https,
            sessions: Mutex::default(),
        })
    }

    fn users(&self) -> MutexGuard<'_, Vec<User>> {
        self.users.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the people who may log in. Who was removed or got another
    /// password is logged out everywhere, except where the change was made.
    pub fn set_users(&self, users: Vec<User>, here: Option<&HeaderMap>) {
        let old = std::mem::replace(&mut *self.users(), users.clone());
        let here = here.and_then(token);
        let hash = |users: &[User], name: &str| {
            let user = users.iter().find(|u| u.name == name);
            user.map(|u| u.password_hash.clone())
        };
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|token, s| {
            let now = hash(&users, &s.user);
            now.is_some() && (Some(token.as_str()) == here || now == hash(&old, &s.user))
        });
    }

    pub fn required(&self) -> bool {
        !self.users().is_empty()
    }

    /// Takes a noticeable part of a second on purpose.
    pub fn check(&self, name: &str, password: &str) -> bool {
        let known = self.users().iter().find(|u| u.name == name).cloned();
        match known {
            Some(u) => matches(password, u.password_hash.reveal()),
            None => {
                matches(password, &self.decoy);
                false
            }
        }
    }

    /// Creates a session and returns the cookie to set.
    pub fn open(&self, user: &str) -> Result<String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let now = Instant::now();
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, s| s.expires > now);
        if sessions.len() >= MAX_SESSIONS {
            let oldest = sessions.iter().min_by_key(|(_, s)| s.expires);
            if let Some(token) = oldest.map(|(t, _)| t.clone()) {
                sessions.remove(&token);
            }
        }
        let session = Session {
            user: user.into(),
            expires: now + LIFETIME,
        };
        sessions.insert(token.clone(), session);
        Ok(self.cookie(&token, LIFETIME.as_secs()))
    }

    fn cookie(&self, token: &str, seconds: u64) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{secure}")
    }

    pub fn user(&self, headers: &HeaderMap) -> Option<String> {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let session = sessions.get(token(headers)?)?;
        (session.expires > Instant::now()).then(|| session.user.clone())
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
        if let Some(token) = token(headers) {
            let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            sessions.remove(token);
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
    fn only_the_right_password_opens() {
        let l = logins();
        assert!(l.check("eva", "správné heslo"));
        assert!(!l.check("eva", "nobody"));
        assert!(!l.check("adam", "nobody"));
        assert!(!l.check("", ""));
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
        assert!(l.check("eva", "jiné heslo") && !l.check("eva", "správné heslo"));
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
