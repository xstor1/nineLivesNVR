//! Logging in with a passkey: the phone or the computer signs a question of ours after it
//! has seen a finger, a face or a PIN (WebAuthn). See `docs/adr/0028-passkeys.md`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow};
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1, ED25519, ParsedPublicKey, RSA_PKCS1_2048_8192_SHA256,
    VerificationAlgorithm,
};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use config::{Secret, User};
use events::Deed;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tracing::{info, warn};
use url::Url;

use crate::code::Checked;
use crate::log::Told;
use crate::settings::{Refusal, internal, refuse};
use crate::{
    Connection, Failure, INTERNAL, LoggingIn, Shared, WRONG_COSTS, check_password, login_entry,
    now_ms,
};

/// So long somebody may look for the finger.
const VALID_MS: i64 = 5 * 60_000;
const MOST: usize = 20;
/// The standard allows no longer ones.
const LONGEST_ID: usize = 1023;
const LONGEST_NAME: usize = 60;
/// Somebody was there, and it was the owner.
const PRESENT_AND_VERIFIED: u8 = 0b101;
const HAS_KEY: u8 = 0b100_0000;

/// What the page may ask for, the best first.
const ALGORITHMS: [i64; 3] = [-8, -7, -257];

fn algorithm(number: i64) -> Option<&'static dyn VerificationAlgorithm> {
    Some(match number {
        -8 => &ED25519,
        -7 => &ECDSA_P256_SHA256_ASN1,
        -257 => &RSA_PKCS1_2048_8192_SHA256,
        _ => return None,
    })
}

/// What is known about a device that can log somebody in. None of it is secret.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Passkey {
    /// Made by the device, in base64 for addresses, as the key.
    pub id: String,
    pub name: String,
    /// The name of the server for which it was made. It works for no other.
    pub host: String,
    /// The number of the kind of signature, as in WebAuthn.
    pub algorithm: i64,
    /// The public one.
    pub key: String,
    pub made_ms: i64,
}

type Kept = BTreeMap<String, Vec<Passkey>>;

/// The passkeys of all people. They are in a file of their own and not in the settings:
/// the recorder reads those, and what only the page needs must never keep it from recording.
pub struct Passkeys {
    path: PathBuf,
    all: Mutex<Kept>,
    /// Held while the disk is busy.
    writing: Mutex<()>,
}

impl Passkeys {
    pub fn new(path: PathBuf, users: &[User]) -> Self {
        let read = std::fs::read(&path).ok();
        let mut all: Kept = read.map_or_else(Kept::new, |text| {
            serde_json::from_slice(&text).unwrap_or_else(|e| {
                warn!("cannot read the passkeys, everybody needs the password: {e}");
                Kept::new()
            })
        });
        all.retain(|name, _| users.iter().any(|u| u.name == *name));
        Self {
            path,
            all: Mutex::new(all),
            writing: Mutex::default(),
        }
    }

    fn all(&self) -> MutexGuard<'_, Kept> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn of(&self, name: &str) -> Vec<Passkey> {
        self.all().get(name).cloned().unwrap_or_default()
    }

    pub fn has(&self, name: &str, id: &str) -> bool {
        let all = self.all();
        all.get(name).is_some_and(|k| k.iter().any(|k| k.id == id))
    }

    /// Whether the page has to offer them.
    pub fn any(&self) -> bool {
        self.all().values().any(|keys| !keys.is_empty())
    }

    /// The person with this passkey.
    fn whose(&self, id: &str) -> Option<(String, Passkey)> {
        self.all().iter().find_map(|(name, keys)| {
            let key = keys.iter().find(|k| k.id == id)?;
            Some((name.clone(), key.clone()))
        })
    }

    /// Who comes later with the same name is somebody else.
    pub fn keep_only(&self, users: &[User]) {
        let known = |name: &String| users.iter().any(|u| u.name == *name);
        if self.all().keys().all(known) {
            return;
        }
        // If the disk refuses, the start of the program sorts them out again.
        self.all().retain(|name, _| known(name));
        let _ = self.change(|all| {
            all.retain(|name, _| known(name));
            Ok(())
        });
    }

    /// Changes the disk first, so that nobody relies on what is not kept.
    fn change(&self, work: impl FnOnce(&mut Kept) -> Result<(), Refusal>) -> Result<(), Refusal> {
        let _turn = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = self.all().clone();
        work(&mut all)?;
        config::write_private(&self.path, &json!(all).to_string()).map_err(|e| {
            warn!("cannot write the passkeys: {e}");
            let text = "the passkeys cannot be saved";
            Refusal(StatusCode::INTERNAL_SERVER_ERROR, vec![text.into()])
        })?;
        *self.all() = all;
        Ok(())
    }
}

/// Questions to sign. They are not kept, so nobody can fill the memory with them: a
/// question shows by itself that it is ours, for what, and until when.
pub struct Challenges {
    key: [u8; 32],
    /// Those that were answered well. Each opens once.
    used: Mutex<HashMap<String, i64>>,
}

impl Challenges {
    pub fn new() -> Result<Self> {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|e| anyhow!("no random numbers: {e}"))?;
        let used = Mutex::default();
        Ok(Self { key, used })
    }

    fn sign(&self, start: &[u8], purpose: &str) -> Option<Hmac<Sha256>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).ok()?;
        mac.update(start);
        mac.update(purpose.as_bytes());
        Some(mac)
    }

    pub fn ask(&self, purpose: &str, now_ms: i64) -> Option<String> {
        let mut text = vec![0; 16];
        getrandom::fill(&mut text).ok()?;
        text.extend((now_ms + VALID_MS).to_be_bytes());
        let mac = self.sign(&text, purpose)?.finalize().into_bytes();
        text.extend(mac);
        Some(BASE64_URL_SAFE_NO_PAD.encode(text))
    }

    /// Until when it counts, if it is ours and for this.
    fn until(&self, question: &str, purpose: &str, now_ms: i64) -> Option<i64> {
        let text = BASE64_URL_SAFE_NO_PAD.decode(question).ok()?;
        let (start, mac) = text.split_at_checked(24)?;
        self.sign(start, purpose)?.verify_slice(mac).ok()?;
        let until = i64::from_be_bytes(start.get(16..)?.try_into().ok()?);
        // The clock may have been put back.
        (now_ms..=now_ms + VALID_MS)
            .contains(&until)
            .then_some(until)
    }

    /// Whether nobody has done so before.
    fn spend(&self, question: &str, until_ms: i64, now_ms: i64) -> bool {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        used.retain(|_, until| *until >= now_ms);
        used.insert(question.to_owned(), until_ms).is_none()
    }
}

/// What the browser says it was asked, and by which page.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    r#type: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: bool,
}

/// The name of the server in the address of a page. Browsers offer passkeys only over
/// HTTPS and never for a number, except on the same computer.
fn host_of(origin: &str) -> Option<String> {
    let url = Url::parse(origin).ok()?;
    let host = url.domain()?;
    (url.scheme() == "https" || url.scheme() == "http" && host == "localhost")
        .then(|| host.to_owned())
}

/// Returns what the browser says, if it was on our page and the device has seen its owner.
/// `at` is where the request itself went, with the port: another program on the same
/// computer must not pass on what somebody signed for it.
fn look(client: &[u8], data: &[u8], kind: &str, host: &str, at: &str) -> Option<Client> {
    let client: Client = serde_json::from_slice(client).ok()?;
    let page = client.r#type == kind && !client.cross_origin;
    let here = host_of(&client.origin)? == host && client.origin.split_once("://")?.1 == at;
    let place = data.get(..32)? == Sha256::digest(host).as_slice();
    let owner = data.get(32)? & PRESENT_AND_VERIFIED == PRESENT_AND_VERIFIED;
    (page && here && place && owner && data.len() >= 37).then_some(client)
}

/// Bytes as the browser sends them.
fn bytes(text: &str) -> Option<Vec<u8>> {
    BASE64_URL_SAFE_NO_PAD.decode(text).ok()
}

/// A question that was signed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    id: String,
    client: String,
    data: String,
    signature: String,
}

pub const LOGIN: &str = "login";

/// Whether this is the passkey, and nobody has seen this answer before.
fn fits(
    questions: &Challenges,
    key: &Passkey,
    signed: &Signed,
    at: &str,
    now_ms: i64,
) -> Option<()> {
    let (client, data) = (bytes(&signed.client)?, bytes(&signed.data)?);
    let said = look(&client, &data, "webauthn.get", &key.host, at)?;
    let until = questions.until(&said.challenge, LOGIN, now_ms)?;
    let known = ParsedPublicKey::new(algorithm(key.algorithm)?, bytes(&key.key)?).ok()?;
    let text = [data.as_slice(), Sha256::digest(&client).as_slice()].concat();
    known.verify_sig(&text, &bytes(&signed.signature)?).ok()?;
    questions
        .spend(&said.challenge, until, now_ms)
        .then_some(())
}

/// Whether the question is one of ours that still counts.
fn is_open(questions: &Challenges, signed: &Signed, now_ms: i64) -> bool {
    let client = bytes(&signed.client);
    let said = client.and_then(|c| serde_json::from_slice::<Client>(&c).ok());
    said.is_some_and(|s| questions.until(&s.challenge, LOGIN, now_ms).is_some())
}

/// What a browser has made for somebody.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    name: String,
    id: String,
    key: String,
    algorithm: i64,
    client: String,
    data: String,
}

fn accept(
    questions: &Challenges,
    purpose: &str,
    made: &Made,
    at: &str,
    now_ms: i64,
) -> Option<Passkey> {
    let (client, data) = (bytes(&made.client)?, bytes(&made.data)?);
    let origin = serde_json::from_slice::<Client>(&client).ok()?.origin;
    let host = host_of(&origin)?;
    let said = look(&client, &data, "webauthn.create", &host, at)?;
    let until = questions.until(&said.challenge, purpose, now_ms)?;
    // Behind the counter: whose make it is, and the id with its length.
    let (length, rest) = data.get(53..)?.split_at_checked(2)?;
    let length = usize::from(u16::from_be_bytes(length.try_into().ok()?));
    let id = bytes(&made.id)?;
    let same = rest.get(..length)? == id && (1..=LONGEST_ID).contains(&length);
    if !same || data.get(32)? & HAS_KEY == 0 {
        return None;
    }
    ParsedPublicKey::new(algorithm(made.algorithm)?, bytes(&made.key)?).ok()?;
    questions
        .spend(&said.challenge, until, now_ms)
        .then(|| Passkey {
            id: made.id.clone(),
            name: made.name.split_whitespace().collect::<Vec<_>>().join(" "),
            host,
            algorithm: made.algorithm,
            key: made.key.clone(),
            made_ms: now_ms,
        })
}

/// Such a question is given only for the password, and counts until that is changed.
fn new_for(app: &Shared, who: &str) -> Option<String> {
    Some(format!("new {} {who}", app.logins.proof(who)?))
}

fn place_of(headers: &HeaderMap) -> String {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    host.unwrap_or_default().to_owned()
}

/// For everybody who opens the page.
pub async fn ask(State(app): State<Shared>) -> Result<Response, Failure> {
    let question = app.challenges.ask(LOGIN, now_ms()).ok_or(INTERNAL)?;
    Ok(fresh(json!({ "challenge": question })))
}

fn fresh(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

pub async fn log_in(
    State(app): State<Shared>,
    connection: Connection,
    headers: HeaderMap,
    Json(signed): Json<Signed>,
) -> Result<Response, Failure> {
    // Goes on without the sender, as with a password.
    let work = tokio::spawn(check_login(app, connection, signed, place_of(&headers)));
    work.await.unwrap_or(Err(INTERNAL))
}

async fn check_login(
    app: Shared,
    connection: Connection,
    signed: Signed,
    at: String,
) -> Result<Response, Failure> {
    let too_many = Failure(StatusCode::TOO_MANY_REQUESTS, "too many attempts");
    let Some(_place) = LoggingIn::begin(&app, &connection) else {
        return Err(too_many);
    };
    // Nobody can guess one, but every try is a line in the log. So they wait in the same
    // line as wrong passwords, no matter from how many addresses they come.
    let refused = async |name: &str| {
        let turn = app.login_queue.acquire();
        let Ok(Ok(_turn)) = tokio::time::timeout(Duration::from_secs(10), turn).await else {
            return Failure(StatusCode::TOO_MANY_REQUESTS, "too many attempts");
        };
        warn!("refused a login");
        app.note(login_entry(
            &app,
            &connection,
            name,
            Deed::Refused,
            "passkey",
        ));
        tokio::time::sleep(WRONG_COSTS).await;
        Failure(StatusCode::UNAUTHORIZED, "this passkey is not known here")
    };
    // Somebody took too long, or the program was started again in between. Nothing is wrong
    // with the passkey.
    if !is_open(&app.challenges, &signed, now_ms()) {
        let text = "this question does not count any more";
        return Err(Failure(StatusCode::CONFLICT, text));
    }
    let Some((name, key)) = app.logins.passkeys.whose(&signed.id) else {
        return Err(refused("").await);
    };
    if fits(&app.challenges, &key, &signed, &at, now_ms()).is_none() {
        return Err(refused(&name).await);
    }
    let (mine, who) = (app.clone(), name.clone());
    let open = move || mine.logins.open_with(&who, &key.id);
    let cookie = tokio::task::spawn_blocking(open).await;
    // It was removed in this moment.
    let Some(cookie) = cookie.ok().and_then(Result::ok) else {
        return Err(refused(&name).await);
    };
    app.note(login_entry(
        &app,
        &connection,
        &name,
        Deed::Login,
        "passkey",
    ));
    Ok(([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response())
}

/// Who asks. Programs and pages without a login have no passkeys.
fn person(app: &Shared, headers: &HeaderMap) -> Result<String, Refusal> {
    let text = "passkeys belong to a person who is logged in";
    app.logins
        .user(headers)
        .ok_or_else(|| Refusal(StatusCode::FORBIDDEN, vec![text.into()]))
}

fn shown(app: &Shared, who: &str) -> Value {
    let keys = app.logins.passkeys.of(who).into_iter();
    let keys: Vec<_> = keys
        .map(|k| json!({ "id": k.id, "name": k.name, "host": k.host, "made_ms": k.made_ms }))
        .collect();
    json!({ "passkeys": keys })
}

pub async fn list(State(app): State<Shared>, headers: HeaderMap) -> Result<Json<Value>, Refusal> {
    Ok(Json(shown(&app, &person(&app, &headers)?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    /// Who finds an open page must not make a way in that stays.
    password: Secret,
}

/// What the browser needs to make one.
pub async fn offer(
    State(app): State<Shared>,
    connection: Connection,
    headers: HeaderMap,
    Json(owner): Json<Owner>,
) -> Result<Response, Refusal> {
    let who = person(&app, &headers)?;
    let purpose = new_for(&app, &who).ok_or_else(internal)?;
    match check_password(&app, &connection, who.clone(), owner.password, None).await {
        // Whoever is logged in has shown the code already.
        Checked::Right | Checked::NeedsCode => {}
        Checked::TooMany => {
            let text = "too many attempts, wait a moment";
            return Err(Refusal(StatusCode::TOO_MANY_REQUESTS, vec![text.into()]));
        }
        _ => {
            app.note(login_entry(&app, &connection, &who, Deed::Refused, ""));
            return Err(refuse("the password is wrong"));
        }
    }
    let question = app.challenges.ask(&purpose, now_ms());
    // A device keeps one for each person and replaces it.
    let id = Sha256::digest(format!("{} {who}", config::APP_NAME));
    Ok(fresh(json!({
        "challenge": question.ok_or_else(internal)?,
        "algorithms": ALGORITHMS,
        "user": { "id": BASE64_URL_SAFE_NO_PAD.encode(id), "name": who },
        "known": app.logins.passkeys.of(&who).iter().map(|k| &k.id).collect::<Vec<_>>(),
    })))
}

pub async fn add(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    headers: HeaderMap,
    Json(made): Json<Made>,
) -> Result<Json<Value>, Refusal> {
    let who = person(&app, &headers)?;
    if !(1..=LONGEST_NAME).contains(&made.name.trim().chars().count())
        || made.name.chars().any(char::is_control)
    {
        return Err(refuse("a name has 1 to 60 characters"));
    }
    let purpose = new_for(&app, &who).ok_or_else(internal)?;
    let at = place_of(&headers);
    let Some(new) = accept(&app.challenges, &purpose, &made, &at, now_ms()) else {
        return Err(refuse(
            "the browser has made a passkey that cannot be used here. Try again",
        ));
    };
    told.about(&new.name);
    let (mine, name) = (app.clone(), who.clone());
    let add = move || {
        mine.logins.passkeys.change(|all| {
            // The password was changed or the person removed while this waited.
            if new_for(&mine, &name).as_ref() != Some(&purpose) {
                return Err(refuse("your login was changed in this moment. Try again"));
            }
            if all.values().flatten().any(|k| k.id == new.id) {
                return Err(refuse("this passkey is known already"));
            }
            let keys = all.entry(name).or_default();
            if keys.len() >= MOST {
                return Err(refuse(
                    "these are too many passkeys, remove an old one first",
                ));
            }
            keys.push(new);
            Ok(())
        })
    };
    tokio::task::spawn_blocking(add)
        .await
        .map_err(|_| internal())??;
    info!("a passkey was added");
    Ok(Json(shown(&app, &who)))
}

/// Takes passkeys away and ends what began with them.
async fn take(
    app: &Shared,
    who: &str,
    which: impl Fn(&Passkey) -> bool + Send + 'static,
) -> Result<(), Refusal> {
    let (mine, name) = (app.clone(), who.to_owned());
    let work = move || {
        mine.logins.passkeys.change(|all| {
            if let Some(keys) = all.get_mut(&name) {
                keys.retain(|k| !which(k));
            }
            all.retain(|_, keys| !keys.is_empty());
            Ok(())
        })?;
        mine.logins.end_without_passkey();
        Ok::<_, Refusal>(())
    };
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| internal())??;
    info!("passkeys were removed");
    Ok(())
}

pub async fn remove(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, Refusal> {
    let who = person(&app, &headers)?;
    let keys = app.logins.passkeys.of(&who);
    let Some(key) = keys.iter().find(|k| k.id == id) else {
        let text = "there is no such passkey";
        return Err(Refusal(StatusCode::NOT_FOUND, vec![text.into()]));
    };
    told.about(&key.name);
    take(&app, &who, move |k| k.id == id).await?;
    Ok(Json(shown(&app, &who)))
}

/// Of somebody else, whose phone is lost.
pub async fn remove_all(
    State(app): State<Shared>,
    Path(name): Path<String>,
) -> Result<Json<Value>, Refusal> {
    if !app.logins.knows(&name) {
        return Err(refuse("there is no such person"));
    }
    take(&app, &name, |_| true).await?;
    crate::settings::general(State(app)).await
}

#[cfg(test)]
pub mod tests {
    use aws_lc_rs::encoding::{AsDer, PublicKeyX509Der};
    use aws_lc_rs::rand::SystemRandom;
    use aws_lc_rs::rsa::KeySize;
    use aws_lc_rs::signature::{
        ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair, RSA_PKCS1_SHA256,
        RsaKeyPair,
    };

    use super::*;

    enum Pair {
        Ed25519(Ed25519KeyPair),
        P256(EcdsaKeyPair),
        Rsa(RsaKeyPair),
    }

    /// A phone or a computer with one passkey.
    pub struct Device {
        pair: Pair,
        pub id: Vec<u8>,
        pub origin: String,
        pub host: String,
        pub flags: u8,
        pub cross: bool,
    }

    fn text(bytes: &[u8]) -> String {
        BASE64_URL_SAFE_NO_PAD.encode(bytes)
    }

    impl Device {
        pub fn new(algorithm: i64) -> Self {
            Self {
                pair: match algorithm {
                    -8 => Pair::Ed25519(Ed25519KeyPair::generate().unwrap()),
                    -7 => {
                        let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
                        Pair::P256(EcdsaKeyPair::generate(kind).unwrap())
                    }
                    _ => Pair::Rsa(RsaKeyPair::generate(KeySize::Rsa2048).unwrap()),
                },
                id: vec![7; 20],
                origin: "https://nvr.example.com".into(),
                host: "nvr.example.com".into(),
                flags: 0b0100_0101,
                cross: false,
            }
        }

        fn key(&self) -> (i64, Vec<u8>) {
            let der = |key: PublicKeyX509Der<'_>| key.as_ref().to_vec();
            match &self.pair {
                Pair::Ed25519(p) => (-8, der(p.public_key().as_der().unwrap())),
                Pair::P256(p) => (-7, der(p.public_key().as_der().unwrap())),
                Pair::Rsa(p) => (-257, der(p.public_key().as_der().unwrap())),
            }
        }

        fn client(&self, kind: &str, question: &str) -> String {
            let (origin, cross) = (&self.origin, self.cross);
            json!({ "type": kind, "challenge": question, "origin": origin, "crossOrigin": cross })
                .to_string()
        }

        fn data(&self) -> Vec<u8> {
            let mut data = Sha256::digest(&self.host).to_vec();
            data.push(self.flags);
            data.extend([0; 4]);
            data
        }

        pub fn make(&self, question: &str) -> Value {
            let mut data = self.data();
            data.extend([0; 16]);
            data.extend(u16::try_from(self.id.len()).unwrap().to_be_bytes());
            data.extend(&self.id);
            data.extend(b"the key once more, in another form");
            let (algorithm, key) = self.key();
            json!({
                "name": " My  phone ", "id": text(&self.id), "key": text(&key),
                "algorithm": algorithm, "data": text(&data),
                "client": text(self.client("webauthn.create", question).as_bytes()),
            })
        }

        pub fn sign(&self, question: &str) -> Value {
            let client = self.client("webauthn.get", question);
            let data = self.data();
            let signed = [&data, Sha256::digest(&client).as_slice()].concat();
            let random = SystemRandom::new();
            let signature = match &self.pair {
                Pair::Ed25519(p) => p.sign(&signed).as_ref().to_vec(),
                Pair::P256(p) => p.sign(&random, &signed).unwrap().as_ref().to_vec(),
                Pair::Rsa(p) => {
                    let mut out = vec![0; p.public_modulus_len()];
                    p.sign(&RSA_PKCS1_SHA256, &random, &signed, &mut out)
                        .unwrap();
                    out
                }
            };
            json!({
                "id": text(&self.id), "client": text(client.as_bytes()), "data": text(&data),
                "signature": text(&signature),
            })
        }
    }

    const AT: &str = "nvr.example.com";
    const NOW: i64 = 1_700_000_000_000;

    fn made(device: &Device, questions: &Challenges, purpose: &str) -> Option<Passkey> {
        let question = questions.ask("eva", NOW).unwrap();
        let made = serde_json::from_value(device.make(&question)).unwrap();
        accept(questions, purpose, &made, AT, NOW)
    }

    fn signed(device: &Device, questions: &Challenges) -> Signed {
        let question = questions.ask(LOGIN, NOW).unwrap();
        serde_json::from_value(device.sign(&question)).unwrap()
    }

    #[test]
    fn each_kind_of_key_opens_once() {
        let questions = Challenges::new().unwrap();
        for algorithm in ALGORITHMS {
            let device = Device::new(algorithm);
            let key = made(&device, &questions, "eva").unwrap();
            assert_eq!(
                (key.name.as_str(), key.host.as_str()),
                ("My phone", "nvr.example.com")
            );
            let answer = signed(&device, &questions);
            assert!(
                fits(&questions, &key, &answer, AT, NOW).is_some(),
                "{algorithm}"
            );
            assert!(
                fits(&questions, &key, &answer, AT, NOW).is_none(),
                "{algorithm}"
            );
            // Another device, a changed answer, and one that comes late.
            let other = signed(&Device::new(algorithm), &questions);
            assert!(fits(&questions, &key, &other, AT, NOW).is_none());
            let mut changed = signed(&device, &questions);
            changed.data = text(&[bytes(&changed.data).unwrap(), vec![0]].concat());
            assert!(fits(&questions, &key, &changed, AT, NOW).is_none());
            let late = signed(&device, &questions);
            assert!(fits(&questions, &key, &late, AT, NOW + VALID_MS + 1).is_none());
            assert!(fits(&questions, &key, &late, AT, NOW + VALID_MS - 1).is_some());
        }
    }

    #[test]
    fn what_was_signed_elsewhere_or_without_the_owner_is_refused() {
        let questions = Challenges::new().unwrap();
        let mut device = Device::new(-7);
        let key = made(&device, &questions, "eva").unwrap();
        type Change = fn(&mut Device);
        let changes: [Change; 7] = [
            |d| d.origin = "https://nvr.example.org".into(),
            |d| d.origin = "https://evil.nvr.example.com".into(),
            |d| d.origin = "http://nvr.example.com".into(),
            |d| d.host = "example.com".into(),
            |d| d.flags = 0b0100_0001,
            |d| d.flags = 0b0100_0100,
            |d| d.cross = true,
        ];
        for (i, change) in changes.into_iter().enumerate() {
            let before = (device.origin.clone(), device.host.clone(), device.flags);
            change(&mut device);
            let answer = signed(&device, &questions);
            assert!(fits(&questions, &key, &answer, AT, NOW).is_none(), "{i}");
            assert!(made(&device, &questions, "eva").is_none(), "{i}");
            (device.origin, device.host, device.flags) = before;
            device.cross = false;
        }
        // Another program on the same computer has another port. Browsers let it ask.
        device.origin = "https://nvr.example.com:8443".into();
        let answer = signed(&device, &questions);
        assert!(fits(&questions, &key, &answer, AT, NOW).is_none());
        let there = "nvr.example.com:8443";
        assert!(fits(&questions, &key, &answer, there, NOW).is_some());
        device.origin = "https://nvr.example.com".into();
        // Question and answer belong together, and to one start of the program.
        let other = Challenges::new().unwrap();
        assert!(fits(&questions, &key, &signed(&device, &other), AT, NOW).is_none());
        let new = questions.ask("eva", NOW).unwrap();
        let mixed = serde_json::from_value(device.sign(&new)).unwrap();
        assert!(fits(&questions, &key, &mixed, AT, NOW).is_none());
        assert!(made(&device, &questions, "ben").is_none());
    }

    #[test]
    fn a_passkey_has_to_be_whole() {
        let questions = Challenges::new().unwrap();
        let device = Device::new(-7);
        for (field, value) in [
            ("algorithm", json!(-8)),
            ("algorithm", json!(-65535)),
            ("key", json!("AAAA")),
            ("id", json!("AAAA")),
            ("client", json!("e30")),
            ("data", json!("AAAA")),
            ("data", json!("*")),
        ] {
            let question = questions.ask("eva", NOW).unwrap();
            let mut wrong = device.make(&question);
            wrong[field] = value;
            let wrong = serde_json::from_value(wrong).unwrap();
            assert!(
                accept(&questions, "eva", &wrong, AT, NOW).is_none(),
                "{field}"
            );
        }
    }

    #[test]
    fn only_names_over_https_and_this_computer_can_have_one() {
        for (origin, host) in [
            ("https://nvr.example.com", Some("nvr.example.com")),
            ("https://nvr.tail1.ts.net", Some("nvr.tail1.ts.net")),
            ("http://localhost:8080", Some("localhost")),
            ("http://nvr.example.com", None),
            ("http://127.0.0.1:8080", None),
            ("https://192.168.0.10", None),
            ("https://[::1]", None),
            ("android:apk-key-hash:x", None),
            ("", None),
        ] {
            assert_eq!(host_of(origin).as_deref(), host, "{origin}");
        }
    }
}
