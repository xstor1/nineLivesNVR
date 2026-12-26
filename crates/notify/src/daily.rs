//! Once a day: what happened, and whether everything is recorded.
//!
//! Whoever gets it every morning also notices the morning on which it does not come.

use std::collections::BTreeMap;

use config::{Notify, Object};
use events::Event;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Message;
use crate::rules::{Urgent, linked};

/// When the computer was off at that time, it is still sent so much later.
const LATE_MS: i64 = 3 * 3_600_000;
/// Shorter gaps are not worth reading about.
const GAP_MS: i64 = 60_000;
/// So many kinds of objects, cameras and gaps are named.
const NAMED: usize = 3;

/// The last summary of a rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Told {
    /// The time of the day that was chosen then.
    at: String,
    due_ms: i64,
}

/// What was sent last, by the name of the rule.
pub type AllTold = BTreeMap<String, Told>;

/// The rules whose summary has to be sent now, each with the time that it is about.
/// `told` is brought up to date and has to be kept, or a restart would send it again.
/// If it is `quiet`, they are sent later.
pub fn due(rules: &[Notify], told: &mut AllTold, quiet: bool, now_ms: i64) -> Vec<Due> {
    let mut all = Vec::new();
    let mut known = AllTold::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let (Some(at), Some((from_ms, to_ms))) = (&rule.daily, rule.last_daily(now_ms)) else {
            continue;
        };
        let new = Told {
            at: at.clone(),
            due_ms: to_ms,
        };
        // A clock that was wrong must not keep it silent for years.
        let last = told.remove(&rule.name);
        let last = last.filter(|t| t.at == *at && t.due_ms <= now_ms);
        match last {
            Some(last) if last.due_ms < to_ms && now_ms - to_ms < LATE_MS => {
                if quiet {
                    known.insert(rule.name.clone(), last);
                    continue;
                }
                all.push(Due {
                    rule: rule.clone(),
                    from_ms,
                    to_ms,
                });
            }
            // One that was just set up begins with the next day.
            _ => {}
        }
        known.insert(rule.name.clone(), new);
    }
    *told = known;
    all
}

/// A summary that has to be sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub rule: Notify,
    pub from_ms: i64,
    pub to_ms: i64,
}

/// What is known about the time of a summary.
#[derive(Debug, Default)]
pub struct Day {
    /// The events, or `None` if nobody looks for any.
    pub seen: Option<Vec<Event>>,
    /// What was worth knowing, chosen by the language model.
    pub highlights: Vec<(String, Event)>,
    /// What does not work now, the worst first.
    pub broken: Vec<String>,
    /// Titles of the cameras by their names, those that this is about.
    pub cameras: Vec<(String, String)>,
    /// For how long there is no recording, by the title of the camera.
    pub missing: Vec<(String, i64)>,
}

/// The most frequent first.
fn counted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<(T, usize)> {
    let mut counts: BTreeMap<T, usize> = BTreeMap::new();
    for item in items {
        *counts.entry(item).or_default() += 1;
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts
}

/// "A, B and 4 others"
fn some(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        n if n > NAMED + 1 => format!("{} and {} others", names[..NAMED].join(", "), n - NAMED),
        1 => names[0].clone(),
        n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

fn lasting(ms: i64) -> String {
    let minutes = (ms + 30_000) / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// The message about it. What does not work comes first.
pub fn summed_up(due: &Due, day: &Day) -> Message {
    let Due {
        rule,
        from_ms,
        to_ms,
    } = due;
    let title_of = |name: &String| {
        let known = day.cameras.iter().find(|(n, _)| n == name);
        known.map_or(name, |(_, title)| title).clone()
    };
    let seen = day.seen.as_ref().map(|events| {
        let mut kinds = counted(events.iter().map(|e| e.object));
        // People are what most want to know about.
        kinds.sort_by_key(|(object, _)| *object != Object::Person);
        let named = kinds.iter().take(NAMED);
        let mut named: Vec<_> = named
            .map(|(object, count)| format!("{} {count}×", object.name()))
            .collect();
        let others: usize = kinds.iter().skip(NAMED).map(|(_, count)| count).sum();
        if others > 0 {
            named.push(format!("others {others}×"));
        }
        match named.as_slice() {
            [] => "nothing was seen".to_owned(),
            named => named.join(", "),
        }
    });
    let all = match day.cameras.len() {
        0 => "There is no camera".to_owned(),
        1 => "The camera is being recorded".to_owned(),
        2 => "Both cameras are being recorded".to_owned(),
        n => format!("All {n} cameras are being recorded"),
    };
    let mut lines = Vec::new();
    let title = match (day.broken.split_first(), &seen) {
        (Some((worst, others)), seen) => {
            lines.extend(others.iter().map(|b| format!("{b}.")));
            lines.extend(seen.as_ref().map(|s| format!("The last day: {s}.")));
            worst.clone()
        }
        (None, Some(seen)) => format!("The last day: {seen}"),
        (None, None) => all.clone(),
    };
    for (text, event) in &day.highlights {
        let time = rule.time_of_day(event.start_ms);
        let known = &event.recognised;
        let name = known.name.as_ref().or(known.plate_name.as_ref());
        let who = name.map_or_else(String::new, |n| format!(", {n}"));
        lines.push(format!("{time} {}{who}: {text}", title_of(&event.camera)));
    }
    let places = counted(day.seen.iter().flatten().map(|e| &e.camera));
    if day.cameras.len() > 1 && !places.is_empty() {
        let most = places.iter().take(NAMED);
        let most: Vec<_> = most.map(|(c, n)| format!("{} {n}×", title_of(c))).collect();
        lines.push(format!("Most at {}.", most.join(", ")));
    }
    if day.broken.is_empty() && seen.is_some() {
        lines.push(format!("{all}."));
    }
    let mut missing: Vec<_> = day.missing.iter().filter(|m| m.1 >= GAP_MS).collect();
    missing.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
    if !missing.is_empty() {
        let gaps = missing.iter();
        let gaps: Vec<_> = gaps
            .map(|(t, ms)| format!("{t} {}", lasting(*ms)))
            .collect();
        lines.push(format!("Not recorded for a while: {}.", some(&gaps)));
    }
    // Without a text, ntfy makes up one.
    if lines.is_empty() {
        lines.push("Nothing else to tell.".into());
    }
    let counts = day.seen.iter().flatten().map(|e| e.object.name());
    let counts: BTreeMap<_, _> = counted(counts).into_iter().collect();
    let highlights = day.highlights.iter();
    let highlights: Vec<_> = highlights
        .map(|(text, event)| json!({ "text": text, "event": event }))
        .collect();
    let missing: Vec<_> = missing
        .iter()
        .map(|(title, ms)| json!({ "camera": title, "ms": ms }))
        .collect();
    Message {
        rule: rule.clone(),
        title,
        text: lines.join("\n"),
        link: linked(rule, &format!("#events?during={from_ms}-{to_ms}")),
        event: None,
        scene: None,
        picture: None,
        urgent: Urgent::No,
        details: json!({ "day": {
            "from_ms": from_ms,
            "to_ms": to_ms,
            "seen": counts,
            "highlights": highlights,
            "broken": day.broken,
            "missing": missing,
        }}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;
    /// 2026-12-23T07:00:00Z
    const SEVEN: i64 = 1_798_009_200_000;
    const DAY: i64 = 24 * HOUR;

    fn rule(more: &str) -> Notify {
        let text = format!(
            "[storage]\nrecordings='/r'\ndata='/d'\n[[camera]]\nname='gate'\nmain='rtsp://h/1'\n\
             [[notify]]\nname='phone'\nurl='https://ntfy.sh/abc'\nweb='http://nvr:8080'\n{more}"
        );
        let config = config::Config::parse(&text, |_| None).unwrap();
        config.notify.into_iter().next().unwrap_or_else(|| {
            // Those that are switched off are not in the list.
            let on = text.replace("enabled = false", "");
            let config = config::Config::parse(&on, |_| None).unwrap();
            let mut rule = config.notify[0].clone();
            rule.enabled = false;
            rule
        })
    }

    #[test]
    fn it_is_sent_once_a_day_and_not_again_after_a_restart() {
        let rules = [rule("daily = \"07:00\"")];
        let mut told = AllTold::new();
        let mut at = |now: i64, quiet: bool| {
            // As it is read from the file.
            told = serde_json::from_str(&json!(told).to_string()).unwrap();
            let due = due(&rules, &mut told, quiet, now);
            due.iter().map(|d| (d.from_ms, d.to_ms)).collect::<Vec<_>>()
        };
        // Set up at eight, so the first one comes on the next day.
        assert_eq!(at(SEVEN + HOUR, false), []);
        assert_eq!(at(SEVEN + DAY - 1, false), []);
        assert_eq!(at(SEVEN + DAY, false), [(SEVEN, SEVEN + DAY)]);
        assert_eq!(at(SEVEN + DAY + 1000, false), []);
        // The computer was off for two days, and at that time.
        let two = SEVEN + 3 * DAY;
        assert_eq!(at(two + HOUR, false), [(two - DAY, two)]);
        // It came back too late for that.
        assert_eq!(at(two + DAY + 4 * HOUR, false), []);
        // Messages rest until eight.
        let quiet = two + 2 * DAY;
        assert_eq!(at(quiet, true), []);
        assert_eq!(at(quiet + HOUR, false), [(quiet - DAY, quiet)]);
    }

    #[test]
    fn a_changed_time_or_a_wrong_clock_does_not_confuse_it() {
        let mut told = AllTold::new();
        let mut at = |rules: &[Notify], now: i64| due(rules, &mut told, false, now).len();
        let seven = [rule("daily = \"07:00\"")];
        let eight = [rule("daily = \"08:00\"")];
        assert_eq!(at(&seven, SEVEN), 0);
        assert_eq!(at(&eight, SEVEN + DAY + 2 * HOUR), 0);
        assert_eq!(at(&eight, SEVEN + 2 * DAY + HOUR), 1);
        // The clock was a year ahead for a moment.
        at(&eight, SEVEN + 365 * DAY);
        assert_eq!(at(&eight, SEVEN + 3 * DAY), 0);
        assert_eq!(at(&eight, SEVEN + 3 * DAY + HOUR), 1);
        // Whoever switches it off and on does not want to hear about the past.
        assert_eq!(
            at(
                &[rule("daily = \"08:00\"\nenabled = false")],
                SEVEN + 4 * DAY
            ),
            0
        );
        assert_eq!(at(&eight, SEVEN + 4 * DAY + HOUR), 0);
        assert_eq!(at(&[rule("")], SEVEN + 5 * DAY + HOUR), 0);
    }

    fn event(camera: &str, object: Object, start_ms: i64) -> Event {
        Event {
            id: 1,
            camera: camera.into(),
            object,
            start_ms,
            last_ms: start_ms,
            end_ms: Some(start_ms),
            score: 0.5,
            best_ms: start_ms,
            area: events::Area::default(),
            zones: vec![],
            speed: None,
            description: None,
            recognised: events::Recognised::default(),
        }
    }

    fn cameras() -> Vec<(String, String)> {
        vec![
            ("gate".into(), "Front gate".into()),
            ("yard".into(), "Yard".into()),
        ]
    }

    fn today() -> Due {
        Due {
            rule: rule(""),
            from_ms: SEVEN - DAY,
            to_ms: SEVEN,
        }
    }

    #[test]
    fn it_tells_what_happened_and_what_is_missing() {
        let mut parcel = event("gate", Object::Person, SEVEN - 2 * HOUR);
        parcel.recognised.name = Some("Anna".into());
        let car = || event("yard", Object::Car, SEVEN - HOUR);
        let day = Day {
            seen: Some(vec![parcel.clone(), car(), car()]),
            highlights: vec![("A woman brings a parcel".into(), parcel)],
            cameras: cameras(),
            missing: vec![
                ("Front gate".into(), 30_000),
                ("Yard".into(), HOUR + 12 * 60_000),
            ],
            ..Day::default()
        };
        let message = summed_up(&today(), &day);
        assert_eq!(message.title, "The last day: person 1×, car 2×");
        assert_eq!(
            message.text,
            "05:00 Front gate, Anna: A woman brings a parcel\n\
             Most at Yard 2×, Front gate 1×.\n\
             Both cameras are being recorded.\n\
             Not recorded for a while: Yard 1 h 12 min."
        );
        let link = format!("http://nvr:8080/#events?during={}-{SEVEN}", SEVEN - DAY);
        assert_eq!(message.link.as_deref(), Some(link.as_str()));
        let day = &message.json()["day"];
        assert_eq!(day["seen"], json!({ "car": 2, "person": 1 }));
        assert_eq!(day["highlights"][0]["event"]["camera"], "gate");
        assert_eq!(
            day["missing"],
            json!([{ "camera": "Yard", "ms": 4_320_000 }])
        );
    }

    #[test]
    fn what_does_not_work_comes_first() {
        let day = Day {
            seen: Some(vec![]),
            broken: vec![
                "Yard is not being recorded".into(),
                "Detection does not work".into(),
            ],
            cameras: cameras(),
            ..Day::default()
        };
        let message = summed_up(&today(), &day);
        assert_eq!(message.title, "Yard is not being recorded");
        assert_eq!(
            message.text,
            "Detection does not work.\nThe last day: nothing was seen."
        );
    }

    #[test]
    fn without_detection_it_tells_about_the_recording() {
        let day = Day {
            cameras: cameras(),
            ..Day::default()
        };
        let message = summed_up(&today(), &day);
        assert_eq!(message.title, "Both cameras are being recorded");
        assert_eq!(message.text, "Nothing else to tell.");
        let many = ["A", "B", "C", "D", "E"].map(String::from);
        assert_eq!(some(&many), "A, B, C and 2 others");
    }
}
