//! Follows events from their beginning until nothing about them changes.

use std::collections::{BTreeMap, BTreeSet};

use config::Object;
use events::{Description, Event, Events, People};
use tracing::warn;

/// More at once would only come from an outage, and nobody reads so many.
const MOST: u32 = 200;
/// A description that takes longer is not waited for.
const PATIENCE_MS: i64 = 60_000;
/// The analysis lets an event go on if the same object is back within ten minutes.
const RESUMES_MS: i64 = 600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Began,
    Ended,
    /// It was taken for something else before. The detection or the language model knows
    /// better now.
    Changed,
    /// It has come into another zone.
    Entered,
    /// The same object is back, so it was not the end.
    Resumed,
    /// The language model has seen it, which may change its kind.
    Described,
    /// A face or a number plate was recognised, or a better one.
    Recognised,
}

#[derive(Debug, Clone, PartialEq)]
pub struct News {
    pub what: What,
    pub event: Event,
    /// What was told about it already, so that everybody can see whether this is the first
    /// time that it matters to them.
    pub earlier: Vec<Earlier>,
}

/// What an event was at some time.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Earlier {
    pub object: Object,
    pub zones: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct Followed {
    pub event: Event,
    /// Rules that are done with it.
    pub done: BTreeSet<String>,
    /// What was said before the event went on, and since when it does. It is about
    /// what was there then, and now it can be somebody else.
    earlier: Option<(i64, Description)>,
    /// Each kind and way it had, once.
    told: Vec<Earlier>,
}

impl Followed {
    fn new(event: Event) -> Self {
        Self {
            event,
            done: BTreeSet::new(),
            earlier: None,
            told: Vec::new(),
        }
    }

    fn tell(&mut self, what: What) -> News {
        let (event, earlier) = (self.event.clone(), self.told.clone());
        let now = Earlier {
            object: event.object,
            zones: event.zones.clone(),
        };
        if !earlier.contains(&now) {
            self.told.push(now);
        }
        News {
            what,
            event,
            earlier,
        }
    }

    /// Since when it goes on, if nobody has looked at that yet.
    fn unseen_since(&self) -> Option<i64> {
        let (since, text) = self.earlier.as_ref()?;
        (self.event.description.as_ref() == Some(text)).then_some(*since)
    }
}

#[derive(Debug, Default)]
pub struct Follower {
    /// Why the names could not be read the last time.
    nameless: Option<String>,
    /// Missing until the first look, which only remembers where to begin.
    last: Option<i64>,
    pub(crate) open: BTreeMap<i64, Followed>,
}

impl Follower {
    /// `people` have the names, if there are any.
    pub fn look(
        &mut self,
        now_ms: i64,
        events: &Events,
        people: Option<&People>,
    ) -> index::Result<Vec<News>> {
        let mut nameless = None;
        // Names are in a database of their own, and events matter without it, too.
        let mut named = |mut event: Event| {
            let name = |people: &People| people.name(std::slice::from_mut(&mut event));
            if let Some(Err(e)) = people.map(name) {
                nameless = Some(e.to_string());
            }
            event
        };
        let newest = events.next_id()? - 1;
        let last = match self.last {
            Some(last) if last <= newest => last,
            // A damaged database was replaced by an empty one.
            Some(_) => {
                self.open.clear();
                newest
            }
            None => newest,
        };
        let mut news = Vec::new();
        let ids: Vec<_> = self.open.keys().copied().collect();
        for id in ids {
            let Some(event) = events.get(id)? else {
                self.open.remove(&id);
                continue;
            };
            let event = named(event);
            let Some(known) = self.open.get_mut(&id) else {
                continue;
            };
            let ended = known.event.end_ms.is_none() && event.end_ms.is_some();
            let resumed = known.event.end_ms.is_some() && event.end_ms.is_none();
            let described =
                event.description.is_some() && known.event.description != event.description;
            let recognised = known.event.recognised != event.recognised;
            let entered = event.zones.len() > known.event.zones.len();
            let changed = known.event.object != event.object;
            known.event = event.clone();
            if resumed {
                known.earlier = None;
            }
            // Only what has ended is described.
            if let (None, Some(text)) = (event.end_ms, &event.description) {
                let since = known.earlier.as_ref().map_or(now_ms, |e| e.0);
                known.earlier = Some((since, text.clone()));
            }
            for (is, what) in [
                (resumed, What::Resumed),
                (changed, What::Changed),
                (entered, What::Entered),
                (recognised, What::Recognised),
                (ended, What::Ended),
                (described, What::Described),
            ] {
                if is {
                    news.push(known.tell(what));
                }
            }
        }
        let mut last = last;
        for event in events.since(last, MOST)? {
            last = event.id;
            let event = named(event);
            let (id, ended) = (event.id, event.end_ms.is_some());
            let mut followed = Followed::new(event);
            news.push(followed.tell(What::Began));
            if ended {
                news.push(followed.tell(What::Ended));
            }
            self.open.insert(id, followed);
        }
        self.last = Some(last);
        if let Some(e) = nameless.as_ref().filter(|_| self.nameless != nameless) {
            warn!("messages have no names, the known people cannot be read: {e}");
        }
        self.nameless = nameless;
        // Whoever has been told is told no more, so this can wait for the end.
        // It may still go on, though.
        self.open
            .retain(|_, f| !settled(&f.event, now_ms - RESUMES_MS));
        Ok(news)
    }

    /// What is there now, by camera.
    pub fn present(&self) -> BTreeMap<(String, Object), usize> {
        let mut present = BTreeMap::new();
        for f in self.open.values().filter(|f| f.event.end_ms.is_none()) {
            let place = (f.event.camera.clone(), f.event.object);
            *present.entry(place).or_default() += 1;
        }
        present
    }
}

/// A little longer than anybody waits, so that rules see it to the end.
pub(crate) fn settled(event: &Event, now_ms: i64) -> bool {
    event
        .end_ms
        .is_some_and(|end| now_ms > end + PATIENCE_MS + 10_000)
}

/// Whether the second check is over, or takes too long.
pub(crate) fn checked(followed: &Followed, now_ms: i64) -> bool {
    let event = &followed.event;
    match (&event.description, followed.unseen_since()) {
        // It was right before, so there is nothing to wait for.
        (Some(said), _) if said.confirmed => true,
        (_, Some(since)) => now_ms >= since + PATIENCE_MS,
        (said, None) => said.is_some() || now_ms >= event.start_ms + PATIENCE_MS,
    }
}

/// Whether the language model sees nothing of what the detection has found.
pub(crate) fn doubted(followed: &Followed) -> bool {
    let said = followed.event.description.as_ref();
    said.is_some_and(|d| !d.confirmed) && followed.unseen_since().is_none()
}

#[cfg(test)]
pub(crate) mod tests {
    use events::{Area, Change, Description};

    use super::*;

    pub const T0: i64 = 1_798_061_400_000;

    pub fn event(id: i64, start_ms: i64) -> Event {
        Event {
            id,
            camera: "gate".into(),
            object: Object::Person,
            start_ms,
            last_ms: start_ms + 500,
            end_ms: None,
            score: 0.8,
            best_ms: start_ms,
            area: Area::default(),
            zones: vec![],
            description: None,
            recognised: events::Recognised::default(),
        }
    }

    pub fn put(db: &mut Events, event: Event) {
        db.apply(&[Change::Event(event)]).unwrap();
    }

    #[test]
    fn every_change_is_told_once_and_the_past_never() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        put(&mut db, event(1, T0 - 5000));
        let mut follower = Follower::default();
        let mut look = |db: &Events, now| {
            let news = follower.look(now, db, None).unwrap();
            let present = follower.present().values().sum::<usize>();
            let news: Vec<_> = news.into_iter().map(|n| (n.event.id, n.what)).collect();
            (news, present)
        };
        assert_eq!(look(&db, T0), (vec![], 0));

        put(&mut db, event(2, T0));
        assert_eq!(look(&db, T0 + 1000), (vec![(2, What::Began)], 1));
        assert_eq!(look(&db, T0 + 2000), (vec![], 1));
        let walks = |zones: &[&str]| Event {
            zones: zones.iter().map(|&z| z.into()).collect(),
            ..event(2, T0)
        };
        put(&mut db, walks(&["Street"]));
        assert_eq!(look(&db, T0 + 2100), (vec![(2, What::Entered)], 1));
        assert_eq!(look(&db, T0 + 2200), (vec![], 1));
        put(&mut db, walks(&["Street", "Yard", "Door"]));
        assert_eq!(look(&db, T0 + 2300), (vec![(2, What::Entered)], 1));
        let ended = Event {
            end_ms: Some(T0 + 3000),
            ..walks(&["Street", "Yard", "Door"])
        };
        put(&mut db, ended);
        assert_eq!(look(&db, T0 + 4000), (vec![(2, What::Ended)], 0));
        let seen = Description {
            text: "A cat.".into(),
            confirmed: true,
        };
        db.described(2, Some(&seen), Some(Object::Cat)).unwrap();
        let news = vec![(2, What::Changed), (2, What::Described)];
        assert_eq!(look(&db, T0 + 6000), (news, 0));
        assert_eq!(look(&db, T0 + 100_000), (vec![], 0));
        // The cat is back.
        let back = Event {
            object: Object::Cat,
            ..event(2, T0)
        };
        put(&mut db, back.clone());
        assert_eq!(look(&db, T0 + 500_000), (vec![(2, What::Resumed)], 1));
        let ended = Event {
            end_ms: Some(T0 + 600_000),
            ..back
        };
        put(&mut db, ended);
        assert_eq!(look(&db, T0 + 601_000), (vec![(2, What::Ended)], 0));
        assert_eq!(look(&db, T0 + 1_300_000), (vec![], 0));
        assert!(follower.open.is_empty());
    }

    /// Whoever waits for a kind in a zone has to find exactly one message that is the first.
    #[test]
    fn it_can_be_seen_what_is_told_for_the_first_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        let mut follower = Follower::default();
        follower.look(T0, &db, None).unwrap();
        let fits = |object, zones: &[String], zone: Option<&str>| {
            object == Object::Person && zone.is_none_or(|z| zones.iter().any(|x| x == z))
        };
        let mut first = |object, zones: &[&str], ended: bool| {
            let event = Event {
                object,
                zones: zones.iter().map(|&z| z.into()).collect(),
                end_ms: ended.then_some(T0 + 500),
                ..event(1, T0)
            };
            put(&mut db, event);
            let news = follower.look(T0 + 1000, &db, None).unwrap();
            [None, Some("Yard")].map(|zone| {
                let new = |n: &&News| {
                    fits(n.event.object, &n.event.zones, zone)
                        && !n.earlier.iter().any(|e| fits(e.object, &e.zones, zone))
                };
                news.iter().filter(new).count()
            })
        };
        assert_eq!(first(Object::Dog, &[], false), [0, 0]);
        assert_eq!(first(Object::Person, &["Street"], false), [1, 0]);
        assert_eq!(first(Object::Dog, &["Street", "Yard"], false), [0, 0]);
        // Two changes at once are not two reasons.
        assert_eq!(first(Object::Person, &["Street", "Yard"], true), [0, 1]);
        assert_eq!(first(Object::Dog, &["Street", "Yard"], false), [0, 0]);
        let way = ["Street", "Yard", "Door"];
        assert_eq!(first(Object::Person, &way, false), [0, 0]);
    }

    #[test]
    fn who_was_recognised_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Events::open(&dir.path().join("events.db")).unwrap();
        let mut people = events::People::open(&dir.path().join("known.db")).unwrap();
        let anna = people.add("Anna").unwrap();
        let mut follower = Follower::default();
        follower.look(T0, &db, Some(&people)).unwrap();
        put(&mut db, event(1, T0));
        follower.look(T0 + 1000, &db, Some(&people)).unwrap();
        let face = events::FaceSeen {
            time_ms: T0,
            jpeg: vec![],
            vector: vec![],
            quality: 0.5,
            person: Some(anna),
            likeness: 0.6,
        };
        let look = events::Look {
            face: Some(face),
            ..Default::default()
        };
        db.looked(1, &look).unwrap();
        let news = follower.look(T0 + 2000, &db, Some(&people)).unwrap();
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].what, What::Recognised);
        assert_eq!(news[0].event.recognised.name.as_deref(), Some("Anna"));
        assert_eq!(
            follower.look(T0 + 3000, &db, Some(&people)).unwrap(),
            vec![]
        );
    }
}
