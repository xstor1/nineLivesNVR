//! Questions to a camera and its answers.

use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use http_auth::parser::ChallengeParser;
use http_auth::{DigestClient, PasswordParams};
use jiff::{SignedDuration, Timestamp};
use roxmltree::{Document, Node};
use sha1::{Digest, Sha1};
use ureq::Agent;
use ureq::http::StatusCode;
use url::Url;

use crate::{DEVICE, Login};

pub const DEVICE_PATH: &str = "/onvif/device_service";
pub const REFUSED: &str = "the camera refused the login; many cameras keep users of their own for \
     ONVIF, which are made in their settings";
/// Basic authentication over HTTP shows the password to the whole network.
pub const BARE: &str = "the camera wants the password without protection, which is not done here; \
     allow Digest authentication in its settings";
const PATIENCE: Duration = Duration::from_secs(5);
/// What a refused login is called: by ONVIF, by WS-Security and in plain words.
const NO_ENTRY: [&str; 4] = [
    "notauthorized",
    "unauthorized",
    "failedauthentication",
    "failedcheck",
];
const ODD: &str = "the camera gives an answer that is not ONVIF";
const LARGEST: u64 = 1 << 20;
const SECURITY: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss";

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Not allowed in XML at all.
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Everything below with this name. Prefixes differ from camera to camera.
pub fn all<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.descendants()
        .filter(move |n| n.tag_name().name() == name)
}

pub fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.tag_name().name() == name)
}

pub fn text<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)?.text()
}

fn agent(patience: Duration) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(patience))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

pub struct Client {
    agent: Agent,
    base: Url,
    login: Login,
    /// Many cameras have a wrong clock and refuse logins from another time.
    ahead: SignedDuration,
}

impl Client {
    pub fn new(host: &str, port: u16, login: Login) -> Result<Self, String> {
        let wrong = "this is not the address of a camera";
        let mut base = Url::parse("http://camera/").map_err(|_| wrong)?;
        base.set_host(Some(host)).map_err(|_| wrong)?;
        base.set_port(Some(port)).map_err(|()| wrong)?;
        Ok(Self {
            agent: agent(PATIENCE),
            base,
            login,
            ahead: SignedDuration::ZERO,
        })
    }

    /// The same for questions whose answers take longer.
    pub fn patient(self, patience: Duration) -> Self {
        let agent = agent(patience);
        Self { agent, ..self }
    }

    /// Where a service is, as other computers would write it.
    pub fn address(&self, path: &str) -> String {
        self.base
            .join(path)
            .map_or_else(|_| self.base.to_string(), Into::into)
    }

    pub fn host(&self) -> &str {
        self.base.host_str().unwrap_or_default()
    }

    /// Returns whether the camera told the time. Everybody may ask for it, so it is asked
    /// without a login first: a wrong one counts with every question, and many cameras
    /// lock out after some.
    pub fn set_clock(&mut self, with_login: bool) -> bool {
        let ask = format!("<GetSystemDateAndTime xmlns=\"{DEVICE}\"/>");
        let time = |answer: Node| {
            let utc = all(answer, "UTCDateTime").next()?;
            let (date, time) = (child(utc, "Date")?, child(utc, "Time")?);
            let number = |node, name| text(node, name)?.trim().parse::<i16>().ok();
            let small = |node, name| i8::try_from(number(node, name)?).ok();
            let date = jiff::civil::Date::new(
                number(date, "Year")?,
                small(date, "Month")?,
                small(date, "Day")?,
            );
            let (h, m, s) = (
                small(time, "Hour")?,
                small(time, "Minute")?,
                small(time, "Second")?,
            );
            let time = jiff::civil::Time::new(h, m, s, 0).ok()?;
            let there = date.ok()?.to_datetime(time);
            let there = there.to_zoned(jiff::tz::TimeZone::UTC).ok()?;
            Some(there.timestamp())
        };
        let there = if with_login {
            self.ask(DEVICE_PATH, &ask, time)
        } else {
            let answer = self.post(DEVICE_PATH, &envelope("", &ask), None);
            answer.and_then(|a| a.read(time))
        };
        if let Ok(there) = there {
            self.ahead = there.duration_since(Timestamp::now());
            return true;
        }
        false
    }

    /// The password itself is never sent, only a value that proves it.
    fn header(&self) -> Result<String, String> {
        let Some((user, password)) = &self.login else {
            return Ok(String::new());
        };
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| "no random numbers")?;
        let now = Timestamp::now()
            .checked_add(self.ahead)
            .unwrap_or_else(|_| Timestamp::now());
        let created = now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
        Ok(security(user, password.reveal(), nonce, &created))
    }

    fn post(&self, path: &str, body: &str, authorization: Option<&str>) -> Result<Answer, String> {
        let mut url = self.base.clone();
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q)));
        url.set_path(path);
        url.set_query(query);
        let mut request = self
            .agent
            .post(url.as_str())
            .header("content-type", "application/soap+xml; charset=utf-8");
        if let Some(value) = authorization {
            request = request.header("authorization", value);
        }
        let mut answer = request
            .send(body)
            .map_err(|_| "the camera does not answer")?;
        // A camera can offer several ways, each in a line of its own.
        let ways = answer.headers().get_all("www-authenticate").iter();
        let ways: Vec<_> = ways.filter_map(|c| c.to_str().ok()).collect();
        let challenge = (!ways.is_empty()).then(|| ways.join(", "));
        let status = answer.status();
        let text = answer.body_mut().with_config().limit(LARGEST);
        Ok(Answer {
            status,
            challenge,
            text: text.read_to_string().unwrap_or_default(),
        })
    }

    /// Sends a question and reads what is wanted from the answer.
    pub fn ask<T>(
        &self,
        path: &str,
        question: &str,
        read: impl FnOnce(Node) -> Option<T>,
    ) -> Result<T, String> {
        self.ask_with(path, "", question, read)
    }

    /// The same with something more in the header.
    pub fn ask_with<T>(
        &self,
        path: &str,
        header: &str,
        question: &str,
        read: impl FnOnce(Node) -> Option<T>,
    ) -> Result<T, String> {
        let body = envelope(&format!("{}{header}", self.header()?), question);
        let mut answer = self.post(path, &body, None)?;
        if answer.status == StatusCode::UNAUTHORIZED
            && let (Some(challenge), Some((user, password))) = (&answer.challenge, &self.login)
        {
            // Some want the login of HTTP instead of the one in the question.
            let mut client = digest(challenge).ok_or(BARE)?;
            let proof = client.respond(&PasswordParams {
                username: user,
                password: password.reveal(),
                uri: path,
                method: "POST",
                body: Some(body.as_bytes()),
            });
            answer = self.post(path, &body, Some(&proof.map_err(|_| REFUSED)?))?;
        }
        answer.read(read)
    }
}

/// The only way in that does not show the password. The library knows others as well,
/// because another part of the program wants them.
fn digest(challenge: &str) -> Option<DigestClient> {
    let mut ways = ChallengeParser::new(challenge).map_while(Result::ok);
    ways.find_map(|way| DigestClient::try_from(&way).ok())
}

fn envelope(header: &str, question: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\">\
         <s:Header>{header}</s:Header><s:Body>{question}</s:Body></s:Envelope>"
    )
}

struct Answer {
    status: StatusCode,
    challenge: Option<String>,
    text: String,
}

impl Answer {
    fn read<T>(&self, read: impl FnOnce(Node) -> Option<T>) -> Result<T, String> {
        if matches!(
            self.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err(REFUSED.into());
        }
        let document = Document::parse(&self.text).map_err(|_| ODD)?;
        let content = all(document.root_element(), "Body").next().ok_or(ODD)?;
        if let Some(fault) = child(content, "Fault") {
            let words = fault.descendants().filter_map(|n| n.text());
            let words: String = words.flat_map(str::split_whitespace).collect();
            let words = words.to_ascii_lowercase();
            return Err(if NO_ENTRY.iter().any(|n| words.contains(n)) {
                REFUSED.into()
            } else {
                "the camera refused this".into()
            });
        }
        read(content).ok_or_else(|| ODD.into())
    }
}

fn security(user: &str, password: &str, nonce: [u8; 16], created: &str) -> String {
    let mut hash = Sha1::new();
    hash.update(nonce);
    hash.update(created);
    hash.update(password);
    let proof = BASE64_STANDARD.encode(hash.finalize());
    let nonce = BASE64_STANDARD.encode(nonce);
    let user = escape(user);
    format!(
        "<Security s:mustUnderstand=\"1\" xmlns=\"{SECURITY}-wssecurity-secext-1.0.xsd\">\
         <UsernameToken><Username>{user}</Username>\
         <Password Type=\"{SECURITY}-username-token-profile-1.0#PasswordDigest\">{proof}</Password>\
         <Nonce EncodingType=\"{SECURITY}-soap-message-security-1.0#Base64Binary\">{nonce}</Nonce>\
         <Created xmlns=\"{SECURITY}-wssecurity-utility-1.0.xsd\">{created}</Created>\
         </UsernameToken></Security>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proof_is_that_of_the_standard() {
        // Example from the ONVIF programmer's guide.
        let nonce = BASE64_STANDARD.decode("LKqI6G/AikKCQrN0zqZFlg==").unwrap();
        let header = security(
            "user",
            "userpassword",
            nonce.try_into().unwrap(),
            "2010-09-16T07:50:45Z",
        );
        assert!(
            header.contains(">tuOSpGlFlIXsozq4HFNeeGeFLEI=<"),
            "{header}"
        );
        assert!(!header.contains("userpassword"));
    }
}
