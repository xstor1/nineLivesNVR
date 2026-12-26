//! Whom to tell about events and troubles: `[[notify]]`, `[alive]` and `[mqtt]`.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use serde::Deserialize;
use url::Url;

use crate::{Camera, Object, Secret};

/// How a message looks for the server that gets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// <https://ntfy.sh> or an own server of it, for phones.
    #[default]
    Ntfy,
    /// Everything about the event, for programs.
    Json,
}

/// Whether it matters if somebody is at home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    #[default]
    Always,
    /// Only while somebody is at home.
    Home,
    /// Only while nobody is.
    Away,
}

/// One address and what is sent there.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notify {
    pub name: String,
    #[serde(default = "crate::default_true")]
    pub enabled: bool,
    /// Whoever knows it can often read the messages, so it is a secret.
    pub url: Secret,
    #[serde(default)]
    pub format: Format,
    /// Sent as `Authorization: Bearer`.
    pub token: Option<Secret>,
    #[serde(default = "crate::default_true")]
    pub events: bool,
    /// Empty lists do not limit anything.
    #[serde(default)]
    pub cameras: Vec<String>,
    /// Also all cameras in these groups, whichever those are at that time.
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub objects: Vec<Object>,
    #[serde(default)]
    pub zones: Vec<String>,
    /// Only who was in one of these zones before, so that coming in is not going out.
    #[serde(default)]
    pub came_from: Vec<String>,
    /// Only what drove at least so fast through a zone that measures it.
    pub min_kmh: Option<f32>,
    /// Events only while people are at home or away, as switched on the page.
    #[serde(default)]
    pub when: When,
    /// Only between these times of the day, such as "22:00" and "06:00".
    pub from: Option<String>,
    pub to: Option<String>,
    /// Name such as `Europe/Prague` in which these times are meant.
    #[serde(default = "utc")]
    pub timezone: String,
    /// Waits until the language model has seen it, and leaves out what it doubts.
    #[serde(default = "crate::default_true")]
    pub checked: bool,
    /// So long no other event of the same camera is sent.
    #[serde(default = "default_pause_s")]
    pub pause_s: f64,
    #[serde(default = "crate::default_true")]
    pub picture: bool,
    /// Events are sent with the highest priority, so that nobody misses them.
    #[serde(default)]
    pub alarm: bool,
    /// Also when another program marks a moment, such as a doorbell. Of all that is
    /// about events only the cameras, the hours, the pause and the picture count.
    #[serde(default)]
    pub bookmarks: bool,
    /// Only those that are called like this, such as "Doorbell".
    #[serde(default)]
    pub bookmark_texts: Vec<String>,
    /// Also when a camera, the recording or the detection fails, at any time of the day.
    #[serde(default)]
    pub troubles: bool,
    /// Once a day at this time, such as "07:00", what happened since the day before.
    /// Of events all that `cameras`, `objects` and `zones` let through count.
    pub daily: Option<String>,
    /// Address of the web pages, to open the event from the message.
    pub web: Option<String>,
}

fn utc() -> String {
    "UTC".into()
}

fn default_pause_s() -> f64 {
    60.0
}

/// Minutes since midnight.
fn minutes(text: &str) -> Option<i32> {
    let (hours, minutes) = text.split_once(':')?;
    let two = |t: &str, most: i32| {
        let digits = t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
        digits
            .then(|| t.parse::<i32>().ok())
            .flatten()
            .filter(|n| *n <= most)
    };
    Some(two(hours, 23)? * 60 + two(minutes, 59)?)
}

pub(crate) fn web_address(text: &str) -> Option<Url> {
    let url = Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then_some(url)
}

impl Notify {
    /// Whether nothing limits it to some cameras. A group without cameras does: it must
    /// not become all of them.
    pub fn is_everywhere(&self) -> bool {
        self.cameras.is_empty() && self.groups.is_empty()
    }

    /// The cameras it is about. Without any, see [`Notify::is_everywhere`].
    pub fn chosen<'a>(&'a self, all: &'a [Camera]) -> Vec<&'a str> {
        let grouped = all.iter().filter(|c| {
            !self.cameras.contains(&c.name) && c.groups.iter().any(|g| self.groups.contains(g))
        });
        let named = self.cameras.iter().map(String::as_str);
        named.chain(grouped.map(|c| c.name.as_str())).collect()
    }

    pub fn covers(&self, camera: &str, all: &[Camera]) -> bool {
        self.is_everywhere() || self.chosen(all).contains(&camera)
    }

    /// Whether the hours allow a message at this moment.
    pub fn awake(&self, time_ms: i64) -> bool {
        let of = |t: &Option<String>| t.as_deref().and_then(minutes);
        let (Some(from), Some(to)) = (of(&self.from), of(&self.to)) else {
            return true;
        };
        let Some(now) = self.clock(time_ms) else {
            return true;
        };
        if from <= to {
            (from..to).contains(&now)
        } else {
            now >= from || now < to
        }
    }

    fn clock(&self, time_ms: i64) -> Option<i32> {
        let zone = TimeZone::get(&self.timezone).ok()?;
        let time = Timestamp::from_millisecond(time_ms).ok()?.to_zoned(zone);
        Some(i32::from(time.hour()) * 60 + i32::from(time.minute()))
    }

    /// Time of the day as people there read it.
    pub fn time_of_day(&self, time_ms: i64) -> String {
        let clock = self.clock(time_ms).unwrap_or_default();
        format!("{:02}:{:02}", clock / 60, clock % 60)
    }

    /// When the summary of the day was due the last time, and the time before that.
    pub fn last_daily(&self, now_ms: i64) -> Option<(i64, i64)> {
        let time = minutes(self.daily.as_deref()?)?;
        let hours = i8::try_from(time / 60).ok()?;
        let minutes = i8::try_from(time % 60).ok()?;
        let zone = TimeZone::get(&self.timezone).ok()?;
        // In the night when the clock is put forward, a time that is left out is an
        // hour later.
        let at = |date: Date| {
            let time = date.at(hours, minutes, 0, 0).to_zoned(zone.clone()).ok()?;
            Some(time.timestamp().as_millisecond())
        };
        let now = Timestamp::from_millisecond(now_ms).ok()?;
        let today = now.to_zoned(zone.clone()).date();
        let last = if at(today)? <= now_ms {
            today
        } else {
            today.yesterday().ok()?
        };
        Some((at(last.yesterday().ok()?)?, at(last)?))
    }

    /// Whether it tells about moments that are called like this.
    pub fn wants_bookmark(&self, text: &str) -> bool {
        let plain = |t: &str| t.trim().to_lowercase();
        let text = plain(text);
        let all = self.bookmark_texts.is_empty();
        self.bookmarks && (all || self.bookmark_texts.iter().any(|t| plain(t) == text))
    }

    /// What is wrong with it.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        self.check(&mut problems);
        problems
    }

    pub(crate) fn check(&self, problems: &mut Vec<String>) {
        let mut wrong = |text: &str| problems.push(format!("message {:?}: {text}", self.name));
        let length = self.name.trim().chars().count();
        if !(1..=64).contains(&length) || self.name.chars().any(char::is_control) {
            wrong("the name needs 1 to 64 characters");
        }
        if web_address(self.url.reveal()).is_none() {
            wrong("url must be an address such as \"https://ntfy.sh/my-secret-topic\"");
        }
        let token = self.token.as_ref().map_or("", Secret::reveal);
        if !token.bytes().all(|b| b.is_ascii_graphic()) {
            wrong("the token may contain only letters, digits and signs without spaces");
        }
        if (self.min_kmh).is_some_and(|kmh| !(1.0..=300.0).contains(&kmh)) {
            wrong("min_kmh must be between 1 and 300");
        }
        let hours = [&self.from, &self.to];
        if self.from.is_some() != self.to.is_some() {
            wrong("from and to belong together");
        } else if !hours
            .iter()
            .all(|t| t.as_deref().is_none_or(|t| minutes(t).is_some()))
        {
            wrong("times are written as \"22:00\"");
        }
        if self.daily.as_deref().is_some_and(|t| minutes(t).is_none()) {
            wrong("daily is a time such as \"07:00\"");
        }
        if TimeZone::get(&self.timezone).is_err() {
            wrong("timezone must be a name such as \"Europe/Prague\"");
        }
        if self.groups.iter().any(|g| g.trim().is_empty()) {
            wrong("groups are names such as \"Inside\"");
        }
        if self.bookmark_texts.iter().any(|t| t.trim().is_empty()) {
            wrong("bookmark_texts are words such as \"Doorbell\"");
        }
        if !(0.0..=86_400.0).contains(&self.pause_s) {
            wrong("pause_s must be from 0 to 86400");
        }
        if self
            .web
            .as_deref()
            .is_some_and(|w| web_address(w).is_none())
        {
            wrong("web must be the address of the pages, such as \"http://192.168.1.5:8080\"");
        }
    }
}

/// `[alive]`: an address that is asked for every minute while recording works. A
/// service somewhere else tells when that stops, because a computer without power
/// cannot tell it itself.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alive {
    #[serde(default = "crate::default_true")]
    pub enabled: bool,
    /// Whoever knows it can pretend that all is well, so it is a secret.
    pub url: Secret,
}

impl Alive {
    pub(crate) fn check(&self, problems: &mut Vec<String>) {
        if web_address(self.url.reveal()).is_none() {
            problems.push("alive: url must be an address such as \"https://hc-ping.com/…\"".into());
        }
    }
}

/// `[mqtt]`: what happens, for Home Assistant and other programs.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mqtt {
    #[serde(default = "crate::default_true")]
    pub enabled: bool,
    /// Host and port of the broker.
    pub server: String,
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// Then nobody in the network can read along, not even the password.
    #[serde(default)]
    pub encrypted: bool,
    /// The certificate of the broker, or of whoever has signed it, as text that begins with
    /// `-----BEGIN CERTIFICATE-----`. Needed only if no usual authority has signed it.
    pub certificate: Option<String>,
    /// All topics begin with it.
    #[serde(default = "default_topic")]
    pub topic: String,
    /// Tells Home Assistant about the cameras, so that they appear by themselves.
    #[serde(default = "crate::default_true")]
    pub discovery: bool,
}

pub(crate) fn default_topic() -> String {
    crate::TITLE.to_lowercase()
}

impl Mqtt {
    pub fn host_and_port(&self) -> Option<(String, u16)> {
        let (host, port) = match self.server.rsplit_once(':') {
            // Only one colon, or an IPv6 address in brackets.
            Some((h, p)) if !h.contains(':') || h.ends_with(']') => (h, p.parse().ok()?),
            None if self.encrypted => (self.server.as_str(), 8883),
            None => (self.server.as_str(), 1883),
            Some(_) => return None,
        };
        let host = host.trim_matches(['[', ']']);
        let valid = |c: char| c.is_ascii_alphanumeric() || ".-_:".contains(c);
        (!host.is_empty() && host.chars().all(valid)).then(|| (host.to_owned(), port))
    }

    /// Those that were given, or `None` if they cannot be read.
    pub fn certificates(&self) -> Option<Vec<Vec<u8>>> {
        let Some(text) = &self.certificate else {
            return Some(Vec::new());
        };
        let all = CertificateDer::pem_slice_iter(text.as_bytes());
        let all: Result<Vec<_>, _> = all.map(|c| c.map(|c| c.to_vec())).collect();
        all.ok().filter(|all| !all.is_empty())
    }

    pub(crate) fn check(&self, problems: &mut Vec<String>) {
        let text = self.certificate.as_deref().unwrap_or_default();
        // It would be shown on the page, and is not needed.
        if text.contains("PRIVATE KEY") {
            problems.push(
                "mqtt: this has the private key of the broker in it. Give only the certificate"
                    .into(),
            );
        } else if text.len() > 65_536 || self.certificates().is_none() {
            let form = "a text that begins with -----BEGIN CERTIFICATE-----";
            problems.push(format!("mqtt: certificate must be {form}"));
        } else if !text.is_empty() && !self.encrypted {
            // Somebody believes that it is, and the password would go in clear.
            problems.push("mqtt: a certificate needs encrypted = true".into());
        }
        if self.host_and_port().is_none() {
            problems
                .push("mqtt: server must be a name and port such as \"192.168.1.5:1883\"".into());
        }
        let part = |p: &str| !p.is_empty() && !p.contains(['+', '#', '\0', ' ', '$']);
        if self.topic.len() > 100 || !self.topic.split('/').all(part) {
            problems.push("mqtt: topic must be a name such as \"ninelives\"".into());
        }
        if self.password.is_some() && self.username.is_none() {
            problems.push("mqtt: a password needs a username".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(more: &str) -> Notify {
        toml::from_str(&format!(
            "name = \"phone\"\nurl = \"https://ntfy.sh/abc\"\n{more}"
        ))
        .unwrap()
    }

    /// 2026-12-23T21:30:00Z
    const EVENING: i64 = 1_798_061_400_000;
    const HOUR: i64 = 3_600_000;

    #[test]
    fn hours_are_those_of_the_place() {
        let night = "from = \"22:00\"\nto = \"06:00\"\n";
        let prague = rule(&format!("{night}timezone = \"Europe/Prague\""));
        // 22:30 there, but 21:30 in Greenwich.
        assert_eq!(prague.time_of_day(EVENING), "22:30");
        assert!(prague.awake(EVENING));
        assert!(!rule(night).awake(EVENING));
        assert!(prague.awake(EVENING + 7 * HOUR));
        assert!(!prague.awake(EVENING + 8 * HOUR));
        let day = rule("from = \"08:00\"\nto = \"20:00\"");
        assert!(day.awake(EVENING - 2 * HOUR) && !day.awake(EVENING));
        assert!(rule("").awake(EVENING));
    }

    #[test]
    fn the_day_ends_at_the_same_time_of_the_clock() {
        let at = |text: &str| text.parse::<Timestamp>().unwrap().as_millisecond();
        let morning = rule("daily = \"07:00\"\ntimezone = \"Europe/Prague\"");
        let last = |now: &str| morning.last_daily(at(now)).unwrap();
        let day = (at("2026-12-22T06:00:00Z"), at("2026-12-23T06:00:00Z"));
        assert_eq!(last("2026-12-23T06:00:00Z"), day);
        assert_eq!(last("2026-12-24T05:59:59Z"), day);
        // The clock was put forward on this day, so it had 23 hours.
        let short = (at("2026-03-28T06:00:00Z"), at("2026-03-29T05:00:00Z"));
        assert_eq!(last("2026-03-29T08:00:00Z"), short);
        // A time that does not exist on this day.
        let night = rule("daily = \"02:30\"\ntimezone = \"Europe/Prague\"");
        let left_out = night.last_daily(at("2026-03-29T08:00:00Z")).unwrap();
        assert_eq!(left_out.1, at("2026-03-29T01:30:00Z"));
        assert_eq!(rule("").last_daily(EVENING), None);
    }

    #[test]
    fn mistakes_are_explained_without_the_address() {
        let of = |more: &str| {
            let mut problems = Vec::new();
            rule(more).check(&mut problems);
            problems.join(" ")
        };
        assert_eq!(of("from = \"22:00\"\nto = \"06:00\""), "");
        assert!(of("from = \"22:00\"").contains("belong together"));
        assert!(of("from = \"25:00\"\nto = \"06:00\"").contains("22:00"));
        assert!(of("timezone = \"Prag\"").contains("Europe/Prague"));
        assert!(of("daily = \"7\"").contains("07:00"));
        assert!(of("bookmark_texts = [\" \"]").contains("Doorbell"));
        assert!(of("web = \"javascript:alert(1)\"").contains("web must be"));
        let secret: Notify = toml::from_str("name = \"x\"\nurl = \"ntfy.sh/hunter2\"").unwrap();
        let mut problems = Vec::new();
        secret.check(&mut problems);
        assert!(problems[0].contains("url must be") && !problems[0].contains("hunter2"));
        assert!(!format!("{secret:?}").contains("hunter2"));
    }

    #[test]
    fn brokers_have_a_usual_port() {
        let of = |server: &str| {
            let mqtt: Mqtt = toml::from_str(&format!("server = \"{server}\"")).unwrap();
            mqtt.host_and_port()
        };
        assert_eq!(of("ha.local"), Some(("ha.local".into(), 1883)));
        assert_eq!(of("10.0.0.5:1884"), Some(("10.0.0.5".into(), 1884)));
        assert_eq!(of("[fe80::1]:1883"), Some(("fe80::1".into(), 1883)));
        for bad in ["", "mqtt://10.0.0.5", "a b", "10.0.0.5:x"] {
            assert_eq!(of(bad), None, "{bad}");
        }
        let safe: Mqtt = toml::from_str("server='ha.local'\nencrypted=true").unwrap();
        assert_eq!(safe.host_and_port(), Some(("ha.local".into(), 8883)));
    }

    #[test]
    fn only_certificates_are_taken_for_one() {
        let of = |text: &str| {
            let text = format!(
                "server='ha'\nencrypted=true\ncertificate={}",
                toml::Value::from(text)
            );
            let mqtt: Mqtt = toml::from_str(&text).unwrap();
            let mut problems = Vec::new();
            mqtt.check(&mut problems);
            (
                mqtt.certificates().map(|c| c.len()),
                problems.pop().unwrap_or_default(),
            )
        };
        let block = |what: &str| format!("-----BEGIN {what}-----\nAAEC\n-----END {what}-----\n");
        let one = block("CERTIFICATE");
        assert_eq!(of(&one), (Some(1), String::new()));
        assert_eq!(of(&format!("Broker\n{one}{one}")).0, Some(2));
        let cut = "-----BEGIN CERTIFICATE-----\nAAEC";
        for bad in ["", "x", cut, &one.replace("AAEC", "?")] {
            assert!(of(bad).1.contains("begins with"), "{bad}");
        }
        let text = format!(
            "server='ha'\ncertificate={}",
            toml::Value::from(one.as_str())
        );
        let mut problems = Vec::new();
        let clear: Mqtt = toml::from_str(&text).unwrap();
        clear.check(&mut problems);
        assert!(problems[0].contains("encrypted = true"), "{problems:?}");
        let (_, problem) = of(&format!("{one}{}", block("PRIVATE KEY")));
        assert!(problem.contains("private key") && !problem.contains("AAEC"));
    }
}
