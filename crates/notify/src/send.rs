//! Sends messages over HTTP.

use std::collections::HashMap;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use config::{Format, Secret};
use serde_json::{Value, json};
use tracing::warn;

use crate::Message;

const TIMEOUT: Duration = Duration::from_secs(15);
/// How long to wait before trying again.
const AGAIN: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
/// Messages that wait while a server does not answer.
const WAITING: usize = 50;

/// What became of the last message of a rule.
#[derive(Debug, Clone)]
struct Fate {
    time_ms: i64,
    error: Option<String>,
}

#[derive(Clone)]
pub struct Sender {
    agent: ureq::Agent,
    fates: Arc<Mutex<HashMap<String, Fate>>>,
    /// Each address has its own turn, so a dead one holds up nobody else.
    turns: Arc<Mutex<HashMap<String, SyncSender<Message>>>>,
}

impl Default for Sender {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .proxy(None)
            // The token would go with it.
            .max_redirects(0)
            .build()
            .new_agent();
        Self {
            agent,
            fates: Arc::default(),
            turns: Arc::default(),
        }
    }
}

impl Sender {
    /// Returns at once. Drops the message if too many wait.
    pub fn queue(&self, message: Message, now_ms: fn() -> i64) {
        let name = message.rule.name.clone();
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        let message = match turns.get(&name) {
            Some(turn) => match turn.try_send(message) {
                Ok(()) => return,
                Err(TrySendError::Full(_)) => {
                    warn!(rule = name, "too many messages wait, one is dropped");
                    return;
                }
                // The thread ended because there was nothing to do.
                Err(TrySendError::Disconnected(message)) => message,
            },
            None => message,
        };
        let (sender, receiver) = sync_channel(WAITING);
        let _ = sender.try_send(message);
        let this = self.clone();
        let work = move || {
            while let Ok(message) = receiver.recv_timeout(Duration::from_secs(60)) {
                this.deliver(&message, &AGAIN, now_ms);
            }
        };
        match std::thread::Builder::new()
            .name("notify".into())
            .spawn(work)
        {
            Ok(_) => {
                turns.insert(name, sender);
            }
            Err(e) => warn!("cannot send messages: {e}"),
        }
    }

    fn deliver(&self, message: &Message, again: &[Duration], now_ms: fn() -> i64) {
        let mut waits = again.iter();
        let error = loop {
            match self.send(message) {
                Ok(()) => break None,
                Err(Refused { text, forever }) => match waits.next() {
                    Some(wait) if !forever => std::thread::sleep(*wait),
                    _ => break Some(text),
                },
            }
        };
        if let Some(error) = &error {
            warn!(rule = message.rule.name, "a message was not sent: {error}");
        }
        self.remember(&message.rule.name, error, now_ms());
    }

    fn remember(&self, name: &str, error: Option<String>, time_ms: i64) {
        let mut fates = self.fates.lock().unwrap_or_else(PoisonError::into_inner);
        fates.insert(name.to_owned(), Fate { time_ms, error });
    }

    /// One attempt, for a trial. The error is in words for the person.
    pub fn attempt(&self, message: &Message, now_ms: fn() -> i64) -> Result<(), String> {
        let result = self.send(message).map_err(|r| r.text);
        self.remember(&message.rule.name, result.clone().err(), now_ms());
        result
    }

    /// When a rule sent its last message, and what went wrong.
    pub fn fates(&self) -> Value {
        let fates = self.fates.lock().unwrap_or_else(PoisonError::into_inner);
        let shown = |f: &Fate| json!({ "time_ms": f.time_ms, "error": f.error });
        fates
            .iter()
            .map(|(name, f)| (name.clone(), shown(f)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    fn send(&self, message: &Message) -> Result<(), Refused> {
        let rule = &message.rule;
        let url = rule.url.reveal();
        let bearer = rule.token.as_ref().map(Secret::reveal);
        let answer = match rule.format {
            Format::Json => {
                let mut request = self
                    .agent
                    .post(url)
                    .header("Content-Type", "application/json");
                if let Some(token) = bearer {
                    request = request.header("Authorization", format!("Bearer {token}"));
                }
                request.send(message.json().to_string())
            }
            Format::Ntfy => {
                let mut request = self
                    .agent
                    .put(url)
                    .header("Title", words(&message.title))
                    .header("Priority", if message.urgent { "high" } else { "default" });
                if let Some(token) = bearer {
                    request = request.header("Authorization", format!("Bearer {token}"));
                }
                if let Some(link) = &message.link {
                    request = request.header("Click", words(link));
                }
                match &message.picture {
                    // A picture takes the place of the text.
                    Some(picture) => request
                        .header("Message", words(&message.text))
                        .header("Filename", "event.jpg")
                        .send(picture.as_slice()),
                    None => request.send(message.text.as_str()),
                }
            }
        };
        match answer {
            Ok(answer) => match answer.status().as_u16() {
                200..=299 => Ok(()),
                status => Err(Refused {
                    text: match status {
                        401 | 403 => format!("the server refuses the token ({status})"),
                        404 => "the server does not know this address (404)".into(),
                        413 => "the message is too large for the server (413)".into(),
                        429 => "the server got too many messages (429)".into(),
                        _ => format!("the server answered {status}"),
                    },
                    forever: matches!(status, 300..=428),
                }),
            },
            // The error of the library may contain the address, which is a secret.
            Err(e) => Err(Refused {
                text: match e {
                    ureq::Error::HostNotFound => "there is no server with this name",
                    ureq::Error::Timeout(_) => "the server does not answer",
                    ureq::Error::Rustls(_) | ureq::Error::Tls(_) => {
                        "the certificate of the server is not trusted"
                    }
                    _ => "the server cannot be reached",
                }
                .into(),
                forever: false,
            }),
        }
    }
}

struct Refused {
    text: String,
    /// Trying again would not help.
    forever: bool,
}

/// Headers can only have plain letters, others are encoded as in e-mails.
fn words(text: &str) -> String {
    if text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return text.to_owned();
    }
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("=?UTF-8?B?{}?=", BASE64_STANDARD.encode(line))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use config::Notify;

    use super::*;

    fn rule(port: u16, more: &str) -> Notify {
        let text = format!(
            "[storage]\nrecordings = \"/r\"\ndata = \"/d\"\n[[notify]]\nname = \"phone\"\n\
             url = \"http://127.0.0.1:{port}/hunter2\"\n{more}"
        );
        config::Config::parse(&text, |_| None)
            .unwrap()
            .notify
            .remove(0)
    }

    /// Answers each request with the next status and returns what it got.
    fn server(answers: &'static [&'static str]) -> (u16, std::thread::JoinHandle<Vec<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serve = move || {
            let one = |status: &&str| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                loop {
                    let mut some = [0; 4096];
                    let n = stream.read(&mut some).unwrap();
                    request.extend(&some[..n]);
                    let text = String::from_utf8_lossy(&request).to_lowercase();
                    let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let length = text
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .map_or(0, |l| l.parse().unwrap());
                    if n == 0 || request.len() >= end + 4 + length {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                request
            };
            answers.iter().map(one).collect()
        };
        (port, std::thread::spawn(serve))
    }

    fn message(rule: Notify) -> Message {
        Message {
            title: "Person at Dvůr".into(),
            text: "A man.".into(),
            link: Some("http://nvr/#camera/yard/1".into()),
            picture: Some(vec![0xff, 0xd8, 1, 2]),
            ..crate::trial(&rule)
        }
    }

    #[test]
    fn a_phone_gets_a_picture_with_words() {
        let (port, server) = server(&["200 OK"]);
        let sender = Sender::default();
        sender
            .attempt(&message(rule(port, "token = \"tk_1\"")), || 5)
            .unwrap();
        let request = server.join().unwrap().remove(0);
        assert!(request.ends_with(&[0xff, 0xd8, 1, 2]));
        let text = String::from_utf8_lossy(&request).to_lowercase();
        let title = format!("title: {}", words("Person at Dvůr")).to_lowercase();
        for part in [
            "put /hunter2 ",
            "message: a man.",
            "authorization: bearer tk_1",
            "click: http://nvr/#camera/yard/1",
            &title,
        ] {
            assert!(text.contains(part), "{part} missing in {text}");
        }
        assert!(sender.fates()["phone"]["error"].is_null());
    }

    #[test]
    fn it_is_tried_again_only_if_that_can_help() {
        let (port, server_a) = server(&["503 Busy", "200 OK"]);
        let sender = Sender::default();
        let json = rule(port, "format = \"json\"");
        sender.deliver(&message(json), &[Duration::ZERO], || 5);
        let requests = server_a.join().unwrap();
        assert_eq!(requests.len(), 2);
        let body = String::from_utf8_lossy(&requests[1]);
        let body: Value = serde_json::from_str(body.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["title"], "Person at Dvůr");
        assert_eq!(body["picture"], "/9gBAg==");
        assert!(sender.fates()["phone"]["error"].is_null());

        // One request only, or the server would wait for a second one.
        let (port, server) = server(&["403 Forbidden"]);
        sender.deliver(&message(rule(port, "")), &[Duration::ZERO], || 5);
        server.join().unwrap();
        let error = sender.fates()["phone"]["error"].to_string();
        assert!(error.contains("refuses the token"), "{error}");
        // Nobody listens there any more.
        sender.deliver(&message(rule(port, "")), &[], || 5);
        let error = sender.fates()["phone"]["error"].to_string();
        assert!(error.contains("cannot be reached") && !error.contains("hunter2"));
    }
}
