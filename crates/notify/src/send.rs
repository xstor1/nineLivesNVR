//! Sends messages over HTTP.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use config::{Format, Notify, Secret};

use crate::rules::Urgent;
use serde_json::{Value, json};
use tracing::warn;

use crate::Message;

const TIMEOUT: Duration = Duration::from_secs(15);
/// When a router starts again, cameras fail and messages about it cannot leave the
/// house. They are worth something an hour later, too.
const PATIENCE: Patience = Patience {
    first: &[Duration::from_secs(5), Duration::from_secs(30)],
    then: Duration::from_secs(60),
    longest: Duration::from_secs(3600),
};
/// How soon a message notices that nobody wants it any more.
const STEP: Duration = Duration::from_millis(500);
/// Messages that wait while a server does not answer.
const WAITING: usize = 50;

/// How often a message is tried again.
struct Patience {
    /// How long to wait at first.
    first: &'static [Duration],
    /// ... and between all further attempts.
    then: Duration,
    /// Nobody needs a message that is older than this.
    longest: Duration,
}

impl Patience {
    /// How long to wait after so many attempts, or `None` to give up.
    fn wait(&self, attempts: usize, age: Duration) -> Option<Duration> {
        let wait = self.first.get(attempts - 1).copied().unwrap_or(self.then);
        (age + wait < self.longest).then_some(wait)
    }
}

/// What became of the last message of a rule.
#[derive(Debug, Clone)]
struct Fate {
    time_ms: i64,
    error: Option<String>,
}

/// A message and when there was something to tell.
type Waiting = (Message, Instant);

/// What one rule still has to send, and who does that.
#[derive(Default)]
struct Turn {
    waiting: VecDeque<Waiting>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct Sender {
    agent: ureq::Agent,
    fates: Arc<Mutex<HashMap<String, Fate>>>,
    /// Each address has its own turn, so a dead one holds up nobody else.
    turns: Arc<Mutex<HashMap<String, Turn>>>,
    /// The rules that are switched on, once they are known.
    rules: Arc<Mutex<Option<Vec<Notify>>>>,
}

impl Default for Sender {
    fn default() -> Self {
        Self::waiting(TIMEOUT)
    }
}

impl Sender {
    fn waiting(timeout: Duration) -> Self {
        let agent = ureq::Agent::config_builder()
            // For everything else than the answer.
            .timeout_global(Some(timeout * 2))
            .timeout_connect(Some(timeout))
            .timeout_recv_response(Some(timeout))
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
            rules: Arc::default(),
        }
    }
}

impl Sender {
    /// The rules as they are now. What waits for another one is not sent any more:
    /// it was deleted, switched off or has got a better address.
    pub fn keep(&self, rules: &[Notify]) {
        let rules = rules.iter().filter(|r| r.enabled).cloned().collect();
        *self.rules.lock().unwrap_or_else(PoisonError::into_inner) = Some(rules);
    }

    fn is_wanted(&self, rule: &Notify) -> bool {
        let rules = self.rules.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |r: &Notify| r.name == rule.name && r.url == rule.url;
        rules.as_ref().is_none_or(|rules| rules.iter().any(same))
    }

    /// Returns at once. If too many wait, the oldest that is not urgent is dropped.
    pub fn queue(&self, message: Message, now_ms: fn() -> i64) {
        let name = message.rule.name.clone();
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = turns.entry(name.clone()).or_default();
        turn.waiting.push_back((message, Instant::now()));
        if turn.waiting.len() > WAITING {
            warn!(rule = name, "too many messages wait, one is dropped");
            let least = turn
                .waiting
                .iter()
                .position(|(m, _)| m.urgent == Urgent::No);
            turn.waiting.remove(least.unwrap_or(0));
        }
        if turn.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let this = self.clone();
        let work = move || {
            while let Some((message, since)) = this.next(&name) {
                this.deliver(&message, since, &PATIENCE, now_ms);
            }
        };
        let thread = std::thread::Builder::new().name("notify".into());
        match thread.spawn(work) {
            Ok(thread) => turn.thread = Some(thread),
            Err(e) => warn!("cannot send messages: {e}"),
        }
    }

    /// The next message of a rule. Without one its thread ends.
    fn next(&self, name: &str) -> Option<Waiting> {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        let next = turns.get_mut(name).and_then(|t| t.waiting.pop_front());
        if next.is_none() {
            turns.remove(name);
        }
        next
    }

    /// `since` is when there was something to tell.
    fn deliver(&self, message: &Message, since: Instant, patience: &Patience, now_ms: fn() -> i64) {
        let name = &message.rule.name;
        let mut attempts = 0;
        let error = loop {
            if !self.is_wanted(&message.rule) {
                return;
            }
            attempts += 1;
            let Err(Refused { text, again }) = self.send(message) else {
                break None;
            };
            let wait = match again {
                Again::Never => None,
                Again::Briefly => patience.first.get(attempts - 1).copied(),
                Again::Later => patience.wait(attempts, since.elapsed()),
            };
            let Some(wait) = wait else {
                break Some(text);
            };
            // It can be seen at once that something is wrong.
            self.remember(name, Some(text), now_ms());
            let until = Instant::now() + wait;
            while Instant::now() < until && self.is_wanted(&message.rule) {
                std::thread::sleep(STEP.min(until.saturating_duration_since(Instant::now())));
            }
        };
        if let Some(error) = &error {
            warn!(rule = name, "a message was not sent: {error}");
        }
        self.remember(name, error, now_ms());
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
                let priority = match message.urgent {
                    Urgent::No => "default",
                    Urgent::Yes => "high",
                    Urgent::Alarm => "urgent",
                };
                let mut request = self
                    .agent
                    .put(url)
                    .header("Title", words(&message.title))
                    .header("Priority", priority);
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
        judged(answer)
    }

    /// Tells a service that watches from outside that all is well.
    pub fn alive(&self, url: &Secret) -> Result<(), String> {
        judged(self.agent.get(url.reveal()).call()).map_err(|r| r.text)
    }
}

type Answer = ureq::http::Response<ureq::Body>;

fn judged(answer: Result<Answer, ureq::Error>) -> Result<(), Refused> {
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
                again: match status {
                    300..=428 => Again::Never,
                    429 | 502..=504 => Again::Later,
                    _ => Again::Briefly,
                },
            }),
        },
        // The error of the library may contain the address, which is a secret.
        Err(e) => Err(Refused {
            again: match e {
                // It has got the message and may only be slow with it, such as a
                // home automation that speaks before it answers.
                ureq::Error::Timeout(ureq::Timeout::RecvResponse | ureq::Timeout::RecvBody) => {
                    Again::Briefly
                }
                _ => Again::Later,
            },
            text: match e {
                ureq::Error::HostNotFound => "there is no server with this name",
                ureq::Error::Timeout(_) => "the server does not answer",
                ureq::Error::Rustls(_) | ureq::Error::Tls(_) => {
                    "the certificate of the server is not trusted"
                }
                _ => "the server cannot be reached",
            }
            .into(),
        }),
    }
}

struct Refused {
    text: String,
    again: Again,
}

/// Whether another attempt can help.
enum Again {
    Never,
    /// Perhaps, but it can also be the message, and others wait behind it.
    Briefly,
    /// The server is away or busy.
    Later,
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
    use std::net::{TcpListener, TcpStream};

    use super::*;

    const ONCE_MORE: Patience = Patience {
        first: &[Duration::ZERO],
        then: Duration::from_secs(3600),
        longest: Duration::from_secs(60),
    };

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

    fn request(stream: &mut TcpStream) -> Vec<u8> {
        let mut request = Vec::new();
        loop {
            let mut some = [0; 4096];
            let n = stream.read(&mut some).unwrap();
            request.extend(&some[..n]);
            let text = String::from_utf8_lossy(&request).to_lowercase();
            let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                assert!(n > 0, "it ended in the middle");
                continue;
            };
            let length = text
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .map_or(0, |l| l.parse().unwrap());
            if n == 0 || request.len() >= end + 4 + length {
                return request;
            }
        }
    }

    fn answer(stream: &mut TcpStream, status: &str) {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    }

    /// Answers each request with the next status and returns what it got.
    fn server(answers: &'static [&'static str]) -> (u16, std::thread::JoinHandle<Vec<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serve = move || {
            let one = |status: &&str| {
                let (mut stream, _) = listener.accept().unwrap();
                let request = request(&mut stream);
                answer(&mut stream, status);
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
    fn a_sign_of_life_is_only_a_question_for_an_address() {
        let (port, server) = server(&["200 OK", "404 Not Found"]);
        let sender = Sender::default();
        let url = rule(port, "").url;
        assert_eq!(sender.alive(&url), Ok(()));
        let error = sender.alive(&url).unwrap_err();
        assert!(
            error.contains("404") && !error.contains("hunter2"),
            "{error}"
        );
        let request = String::from_utf8(server.join().unwrap().remove(0)).unwrap();
        assert!(request.starts_with("GET /hunter2 HTTP/1.1"), "{request}");
        assert_eq!(sender.fates(), json!({}));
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
        sender.deliver(&message(json), Instant::now(), &ONCE_MORE, || 5);
        let requests = server_a.join().unwrap();
        assert_eq!(requests.len(), 2);
        let body = String::from_utf8_lossy(&requests[1]);
        let body: Value = serde_json::from_str(body.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["title"], "Person at Dvůr");
        assert_eq!(body["picture"], "/9gBAg==");
        assert!(sender.fates()["phone"]["error"].is_null());

        // One request only, or the server would wait for a second one.
        let (port, server) = server(&["403 Forbidden"]);
        sender.deliver(&message(rule(port, "")), Instant::now(), &ONCE_MORE, || 5);
        server.join().unwrap();
        let error = sender.fates()["phone"]["error"].to_string();
        assert!(error.contains("refuses the token"), "{error}");
        // Nobody listens there any more.
        sender.deliver(&message(rule(port, "")), Instant::now(), &ONCE_MORE, || 5);
        let error = sender.fates()["phone"]["error"].to_string();
        assert!(error.contains("cannot be reached") && !error.contains("hunter2"));
    }

    #[test]
    fn a_message_outlives_a_router_that_starts_again() {
        let (mut attempts, mut age) = (1, Duration::ZERO);
        while let Some(wait) = PATIENCE.wait(attempts, age) {
            assert!(wait <= Duration::from_secs(60), "it comes soon after");
            (attempts, age) = (attempts + 1, age + wait);
        }
        assert!(age > Duration::from_secs(50 * 60), "given up after {age:?}");
        assert!(age <= Duration::from_secs(60 * 60));
        // Those that waited behind it are not tried for long any more.
        assert_eq!(PATIENCE.wait(1, Duration::from_secs(3600)), None);
    }

    #[test]
    fn nothing_is_sent_by_a_rule_that_is_gone() {
        const LONG: Patience = Patience {
            first: &[],
            then: Duration::from_secs(20),
            longest: Duration::from_secs(60),
        };
        // Nobody listens there.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let sender = Sender::default();
        let message = message(rule(port, ""));
        sender.keep(std::slice::from_ref(&message.rule));
        let started = Instant::now();
        let other = sender.clone();
        let waits =
            std::thread::spawn(move || other.deliver(&message, Instant::now(), &LONG, || 5));
        // What is wrong can be seen while it is still being tried.
        while sender.fates().get("phone").is_none() {
            assert!(started.elapsed() < Duration::from_secs(10), "it is silent");
            std::thread::sleep(Duration::from_millis(10));
        }
        sender.keep(&[]);
        waits.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_message_the_server_cannot_digest_does_not_hold_up_the_others() {
        const SHORT: Patience = Patience {
            first: &[Duration::ZERO],
            then: Duration::from_millis(100),
            longest: Duration::from_secs(3),
        };
        let (port, server) = server(&["500 Broken", "500 Broken"]);
        let sender = Sender::default();
        sender.deliver(&message(rule(port, "")), Instant::now(), &SHORT, || 5);
        server.join().unwrap();
        // With another attempt nobody would have answered any more.
        let error = sender.fates()["phone"]["error"].to_string();
        assert!(error.contains("500"), "{error}");
    }

    #[test]
    fn the_newest_and_the_urgent_ones_outlive_a_long_outage() {
        // It takes connections, but answers only after all messages are there.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let rule = rule(listener.local_addr().unwrap().port(), "");
        let sender = Sender::default();
        for number in 0..WAITING + 10 {
            let message = Message {
                title: format!("number {number}."),
                urgent: if number == 3 {
                    Urgent::Alarm
                } else {
                    Urgent::No
                },
                picture: None,
                ..message(rule.clone())
            };
            sender.queue(message, || 5);
        }
        let last = format!("number {}.", WAITING + 9);
        let (mut got, started) = (String::new(), Instant::now());
        while !got.contains(&last) && started.elapsed() < Duration::from_secs(10) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    got += &String::from_utf8_lossy(&request(&mut stream));
                    answer(&mut stream, "200 OK");
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(got.contains(&last), "the newest is missing");
        assert!(got.contains("number 3."), "the urgent one is missing");
        assert!(got.to_lowercase().contains("priority: urgent"));
        assert!(!got.contains("number 5."), "more waited than may");
    }

    #[test]
    fn a_server_that_took_the_message_does_not_get_it_for_an_hour() {
        const SHORT: Patience = Patience {
            first: &[Duration::ZERO],
            then: Duration::from_millis(50),
            longest: Duration::from_secs(3),
        };
        // It takes everything and plays an announcement before it answers.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let sender = Sender::waiting(Duration::from_millis(200));
        sender.deliver(&message(rule(port, "")), Instant::now(), &SHORT, || 5);
        listener.set_nonblocking(true).unwrap();
        let mut came = 0;
        while listener.accept().is_ok() {
            came += 1;
        }
        assert_eq!(came, 2);
        let error = sender.fates()["phone"]["error"].to_string();
        assert!(error.contains("does not answer"), "{error}");
    }
}
