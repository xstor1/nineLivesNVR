//! What a camera notices itself. It is asked again and again and answers when there is
//! something, or after some seconds (a pull point, as every camera with ONVIF events has).

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use config::OwnEvent;
use roxmltree::Node;

use crate::soap::{Client, all, child, escape};
use crate::{Device, path};

const EVENTS: &str = "http://www.onvif.org/ver10/events/wsdl";
const NOTIFY: &str = "http://docs.oasis-open.org/wsn/b-2";
const ACTIONS: &str = "http://www.onvif.org/ver10/events/wsdl";
const MANAGER: &str = "http://docs.oasis-open.org/wsn/bw-2/SubscriptionManager";
const ADDRESSING: &str = "http://www.w3.org/2005/08/addressing";

/// How long a camera may wait before it answers that there is nothing.
const WAITS: Duration = Duration::from_secs(10);
const PATIENCE: Duration = Duration::from_secs(20);
/// A camera forgets whoever does not ask again within this time.
const REMEMBERS: Duration = Duration::from_secs(120);
const RENEW_EVERY: Duration = Duration::from_secs(40);
const MOST: usize = 32;
const MOST_TOPICS: usize = 500;

/// Something that began or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Told {
    pub what: OwnEvent,
    /// `None` for something without a length.
    pub on: Option<bool>,
    /// Not news, only how it is at the beginning.
    pub known: bool,
    /// Two of the same kind, such as two inputs, have different ones.
    pub source: u64,
}

/// Where the camera keeps what it has to tell.
pub struct Listener {
    client: Client,
    path: String,
    /// As the camera wrote it, because it may compare.
    address: String,
    /// What the camera wants to hear back with each question.
    reference: String,
    renewed: Instant,
    /// The camera has answered the last question.
    answers: bool,
}

/// Which kind a word of a camera stands for. Every maker has names of its own, so parts
/// of words count and the first that fits.
fn kind(word: &str) -> Option<OwnEvent> {
    let word = word.to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|p| word.contains(p));
    Some(if has(&["visitor", "doorbell", "callbutton"]) {
        OwnEvent::Doorbell
    } else if has(&["people", "person", "human", "face", "pedestrian"]) {
        OwnEvent::Person
    } else if has(&["vehicle"]) {
        OwnEvent::Vehicle
    } else if has(&["dogcat", "animal", "ispet", "petdetect"]) {
        OwnEvent::Animal
    } else if has(&["tamper", "scenechange"]) {
        OwnEvent::Covered
    } else if has(&["digitalinput"]) {
        OwnEvent::Input
    } else if has(&["detectedsound"]) {
        OwnEvent::Sound
    } else if has(&["linedetector", "linecross"]) {
        OwnEvent::Line
    } else if has(&["fielddetector", "intrusion"]) {
        OwnEvent::Area
    } else if has(&["motion"]) {
        OwnEvent::Motion
    } else {
        return None;
    })
}

fn state(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "active" | "on" => Some(true),
        "false" | "0" | "inactive" | "off" => Some(false),
        _ => None,
    }
}

/// One message can tell about several things, each with a value of its own.
fn read(message: Node) -> Vec<Told> {
    let topic = child(message, "Topic").and_then(|t| t.text());
    let topic = kind(topic.unwrap_or_default());
    let content = all(message, "Message").find(|m| m.has_attribute("UtcTime"));
    let Some(content) = content.or_else(|| all(message, "Message").last()) else {
        return Vec::new();
    };
    let operation = content.attribute("PropertyOperation").unwrap_or_default();
    let known = operation == "Initialized";
    // It is gone, and so is what it said.
    let gone = operation == "Deleted";
    let mut source = DefaultHasher::new();
    let from = child(content, "Source").into_iter();
    for item in from.flat_map(|s| all(s, "SimpleItem")) {
        (item.attribute("Name"), item.attribute("Value")).hash(&mut source);
    }
    let source = source.finish();
    let mut told: Vec<Told> = Vec::new();
    let items = child(content, "Data").into_iter();
    for item in items.flat_map(|data| all(data, "SimpleItem")) {
        let name = item.attribute("Name").unwrap_or_default();
        // The number of an object says nothing, even if it is 1.
        if name.to_ascii_lowercase().ends_with("id") {
            continue;
        }
        let value = state(item.attribute("Value").unwrap_or_default());
        let name = kind(name);
        // "IsMotion" says less than a topic about people.
        let what = name.filter(|n| *n != OwnEvent::Motion).or(topic).or(name);
        let (Some(what), Some(on)) = (what, value) else {
            continue;
        };
        let on = Some(on && !gone);
        match told.iter_mut().find(|t| t.what == what) {
            Some(before) => before.on = before.on.max(on),
            None => told.push(Told {
                what,
                on,
                known,
                source,
            }),
        }
    }
    // Who has crossed a line is a number and no state.
    if let (true, Some(what @ (OwnEvent::Line | OwnEvent::Doorbell))) = (told.is_empty(), topic)
        && !gone
    {
        told.push(Told {
            what,
            on: None,
            known,
            source,
        });
    }
    told
}

/// The addresses that the questions about events need.
fn addressed(action: &str, to: &str, reference: &str) -> String {
    let to = escape(to);
    format!(
        "<Action xmlns=\"{ADDRESSING}\">{action}</Action>\
         <To xmlns=\"{ADDRESSING}\">{to}</To>{reference}"
    )
}

/// What a camera wants back, written anew: its own prefixes mean nothing in a question.
fn reference(answer: Node) -> String {
    let parameters = all(answer, "ReferenceParameters").next();
    let parameters = parameters.into_iter().flat_map(|p| p.children());
    let write = |n: Node| {
        // A name comes from a parsed document, so it is one.
        let (name, space) = (n.tag_name().name(), n.tag_name().namespace());
        let (space, value) = (
            escape(space.unwrap_or_default()),
            escape(n.text().unwrap_or_default()),
        );
        format!("<{name} xmlns=\"{space}\">{value}</{name}>")
    };
    parameters.filter(Node::is_element).map(write).collect()
}

impl Device {
    /// What it can tell about, as far as it says so.
    pub fn offers(&self) -> Result<BTreeSet<OwnEvent>, String> {
        let Some(events) = &self.events else {
            return Ok(BTreeSet::new());
        };
        let action = format!("{ACTIONS}/EventPortType/GetEventPropertiesRequest");
        let header = addressed(&action, &self.client.address(events), "");
        let ask = format!("<GetEventProperties xmlns=\"{EVENTS}\"/>");
        self.client.ask_with(events, &header, &ask, |answer| {
            let topics = all(answer, "TopicSet").next()?.descendants();
            let topics = topics.filter(|n| n.attributes().any(|a| a.name() == "topic"));
            let topics = topics.take(MOST_TOPICS);
            let offered = |topic: Node| {
                let names = topic.ancestors().map(|n| n.tag_name().name());
                let names: Vec<_> = names.take_while(|n| *n != "TopicSet").collect();
                let items = all(topic, "SimpleItemDescription");
                let items = items.filter_map(|i| kind(i.attribute("Name")?));
                let items: BTreeSet<_> = items.filter(|i| *i != OwnEvent::Motion).collect();
                let topic = kind(&names.join("/")).filter(|_| items.is_empty());
                items.into_iter().chain(topic).collect::<Vec<_>>()
            };
            Some(topics.flat_map(offered).collect())
        })
    }

    pub fn listen(self) -> Result<Listener, String> {
        let events = self.events.ok_or("this camera tells nothing by itself")?;
        let client = self.client.patient(PATIENCE);
        let ask = format!(
            "<CreatePullPointSubscription xmlns=\"{EVENTS}\">\
             <InitialTerminationTime>PT{}S</InitialTerminationTime></CreatePullPointSubscription>",
            REMEMBERS.as_secs()
        );
        let action = format!("{ACTIONS}/EventPortType/CreatePullPointSubscriptionRequest");
        let header = addressed(&action, &client.address(&events), "");
        let (address, reference) = client.ask_with(&events, &header, &ask, |answer| {
            let place = all(answer, "SubscriptionReference").next()?;
            let address = all(place, "Address").next()?.text()?.trim().to_owned();
            Some((address, reference(place)))
        })?;
        Ok(Listener {
            path: path(&address).ok_or("the camera gives an answer that is not ONVIF")?,
            client,
            address,
            reference,
            renewed: Instant::now(),
            answers: true,
        })
    }
}

impl Listener {
    fn ask<T>(
        &self,
        action: &str,
        question: &str,
        read: impl FnOnce(Node) -> Option<T>,
    ) -> Result<T, String> {
        let header = addressed(action, &self.address, &self.reference);
        self.client.ask_with(&self.path, &header, question, read)
    }

    /// Waits for news, but only some seconds.
    pub fn news(&mut self) -> Result<Vec<Told>, String> {
        if self.renewed.elapsed() >= RENEW_EVERY {
            self.renewed = Instant::now();
            let (action, seconds) = (format!("{MANAGER}/RenewRequest"), REMEMBERS.as_secs());
            let ask = format!(
                "<Renew xmlns=\"{NOTIFY}\"><TerminationTime>PT{seconds}S</TerminationTime></Renew>"
            );
            // Some do not know this and remember whoever asks. If not, the next question
            // fails.
            let _ = self.ask(&action, &ask, |_| Some(()));
        }
        let ask = format!(
            "<PullMessages xmlns=\"{EVENTS}\"><Timeout>PT{}S</Timeout>\
             <MessageLimit>{MOST}</MessageLimit></PullMessages>",
            WAITS.as_secs()
        );
        let action = format!("{ACTIONS}/PullPointSubscription/PullMessagesRequest");
        let told = self.ask(&action, &ask, |answer| {
            all(answer, "PullMessagesResponse").next()?;
            let messages = all(answer, "NotificationMessage").take(4 * MOST);
            Some(messages.flat_map(read).collect())
        });
        self.answers = told.is_ok();
        told
    }
}

impl Drop for Listener {
    /// Cameras remember only a few that listen.
    fn drop(&mut self) {
        if !self.answers {
            return;
        }
        let ask = format!("<Unsubscribe xmlns=\"{NOTIFY}\"/>");
        let _ = self.ask(&format!("{MANAGER}/UnsubscribeRequest"), &ask, |_| Some(()));
    }
}
