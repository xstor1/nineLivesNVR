//! What was worth knowing in a time, chosen by the language model.
//!
//! Made only when somebody asks. The model gets the descriptions of events and
//! no pictures, so this takes no further memory and about three seconds. More than it
//! can read at once is read in parts, and it chooses again from what is left. It
//! chooses lines and shortens them. Time and camera come from the event: in free
//! text the model made one person of two.

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use config::{Config, Describe, Object};
use events::Event;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::found::{BAD, Wanted};
use crate::login::Sight;
use crate::people::named;
use crate::{DAY_MS, Failure, Period, Shared};

const INSTRUCTIONS: &str = include_str!("summary.txt");
const WHICH: &str = include_str!("summary_which.txt");
const TELL: &str = include_str!("summary_tell.txt");
/// It may be busy with an event. Nobody reads on for longer than this.
const TIMEOUT: Duration = Duration::from_secs(30);
/// For all parts together. What was read until then is remembered for the next try.
const TIMEOUT_ALL: Duration = Duration::from_secs(50);
const LONGEST_ANSWER: u64 = 1 << 20;
const LONGEST_TEXT: usize = 100;
const MOST_CHOSEN: usize = 4;
const LONGEST_TIME_MS: i64 = 8 * DAY_MS;
/// More than a busy home has in that time.
pub(crate) const MOST_EVENTS: u32 = 20_000;
/// The model that is installed reads 4096 tokens. A line has 90 at most.
const MOST_LINES: usize = 32;
/// Twelve parts take the graphics card for about 20 s.
const MOST_READ: usize = 12 * MOST_LINES;
const LONGEST_LINE: usize = 240;
/// The same kind of object on the same camera is told once in this time.
const TOGETHER_MS: i64 = 600_000;
const REMEMBERED: usize = 100;
/// Fewer are read as fast as a summary.
const FEWEST_LINES: usize = 3;

const NOT_NOW: Failure = Failure(
    StatusCode::SERVICE_UNAVAILABLE,
    "the language model does not answer right now",
);

/// A line, counted from 1, and what it says in short.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Chosen {
    line: usize,
    text: String,
}

/// Question and answer.
type Known = VecDeque<(String, Vec<Chosen>)>;

/// What the model has to do with the lines.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// Choose so many from a part, without texts.
    Which(usize),
    /// Choose the last ones and shorten them.
    Tell,
}

/// Locked while the model is asked, one question at a time.
#[derive(Default)]
pub struct Summaries(Arc<tokio::sync::Mutex<Known>>);

/// Events of one kind that follow each other on a camera.
struct Visit<'a> {
    /// The one that was seen best, of those with a description.
    best: &'a Event,
    start_ms: i64,
    last_ms: i64,
}

impl Visit<'_> {
    fn text(&self) -> Option<&str> {
        self.best.description.as_ref().map(|d| d.text.as_str())
    }
}

/// `events` are in the order of time.
fn visits(events: &[Event]) -> Vec<Visit<'_>> {
    let mut visits: Vec<Visit> = Vec::new();
    for e in events.iter().filter(|e| e.description.is_some()) {
        let near = |v: &&mut Visit| {
            let same = v.best.camera == e.camera && v.best.object == e.object;
            same && e.start_ms - v.last_ms < TOGETHER_MS
        };
        if let Some(v) = visits.iter_mut().rev().find(near) {
            v.last_ms = v.last_ms.max(e.last_ms);
            if e.score > v.best.score {
                v.best = e;
            }
            continue;
        }
        visits.push(Visit {
            best: e,
            start_ms: e.start_ms,
            last_ms: e.last_ms,
        });
    }
    visits
}

/// People first if there is no room for all, then what stayed longest.
fn fitting(mut visits: Vec<Visit<'_>>) -> Vec<Visit<'_>> {
    let person = |v: &Visit| v.best.object == Object::Person;
    visits.sort_by_key(|v| (!person(v), Reverse(v.last_ms - v.start_ms)));
    visits.truncate(MOST_READ);
    visits.sort_by_key(|v| v.start_ms);
    visits
}

/// What the model gets to read, a line for each visit.
fn lines(visits: &[Visit], config: &Config) -> Vec<String> {
    let line = |v: &Visit| {
        let Event { camera, object, .. } = v.best;
        let known = config.cameras.iter().find(|c| c.name == *camera);
        let title = known.map_or(camera, |c| &c.title);
        let text = v.text().unwrap_or_default();
        let line = format!("{title}, {}: {text}", object.name());
        line.chars().take(LONGEST_LINE).collect::<String>()
    };
    visits.iter().map(line).collect()
}

fn question(settings: &Describe, step: Step, lines: &[&str]) -> Value {
    let object = |properties: Value| {
        let names: Vec<_> = properties.as_object().into_iter().flatten().collect();
        let names: Vec<_> = names.iter().map(|(name, _)| name).collect();
        json!({ "type": "object", "required": names, "additionalProperties": false,
                "properties": properties })
    };
    let line = json!({ "type": "integer", "minimum": 1, "maximum": lines.len() });
    let (name, most, one, how) = match step {
        Step::Which(most) => ("lines", most, line, WHICH),
        Step::Tell => {
            let text = json!({ "type": "string", "maxLength": LONGEST_TEXT });
            let one = object(json!({ "line": line, "text": text }));
            ("highlights", MOST_CHOSEN, one, TELL)
        }
    };
    let mut list = serde_json::Map::new();
    list.insert(
        name.into(),
        json!({ "type": "array", "minItems": 1, "maxItems": most, "items": one }),
    );
    let schema = object(Value::Object(list));
    let numbered = lines.iter().enumerate();
    let numbered: Vec<_> = numbered.map(|(i, l)| format!("{}. {l}", i + 1)).collect();
    let mut question = json!({
        "messages": [
            { "role": "system", "content": format!("{INSTRUCTIONS}\n{how}") },
            { "role": "user", "content": numbered.join("\n") },
        ],
        "temperature": 0,
        // Room for the longest texts, or the end of the answer would be missing.
        "max_tokens": 400,
        "response_format": {
            "type": "json_schema",
            "json_schema": { "name": name, "strict": true, "schema": schema },
        },
        "chat_template_kwargs": { "enable_thinking": false },
    });
    if let Some(model) = &settings.model {
        question["model"] = model.as_str().into();
    }
    question
}

/// The answer comes from outside. Lines that do not exist are left out.
fn understand(answer: &str, step: Step, count: usize) -> Option<Vec<Chosen>> {
    #[derive(Deserialize)]
    struct Said {
        highlights: Vec<Chosen>,
    }
    #[derive(Deserialize)]
    struct Numbers {
        lines: Vec<usize>,
    }
    let answer: Value = serde_json::from_str(answer).ok()?;
    let said = answer["choices"][0]["message"]["content"].as_str()?;
    let mut chosen: Vec<Chosen> = Vec::new();
    if let Step::Which(most) = step {
        let said: Numbers = serde_json::from_str(said).ok()?;
        for line in said.lines {
            if (1..=count).contains(&line) && !chosen.iter().any(|c| c.line == line) {
                let text = String::new();
                chosen.push(Chosen { line, text });
            }
        }
        chosen.truncate(most);
        chosen.sort_by_key(|c| c.line);
        return Some(chosen);
    }
    let said: Said = serde_json::from_str(said).ok()?;
    for Chosen { line, text } in said.highlights {
        let words = text.split(|c: char| c.is_whitespace() || c.is_control());
        let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
        let text: String = words.join(" ").chars().take(LONGEST_TEXT).collect();
        let text = text.trim_end_matches('.').to_owned();
        let known = chosen.iter().any(|c| c.line == line || c.text == text);
        if (1..=count).contains(&line) && !text.is_empty() && !known {
            chosen.push(Chosen { line, text });
        }
    }
    chosen.truncate(MOST_CHOSEN);
    chosen.sort_by_key(|c| c.line);
    Some(chosen)
}

/// Asks unless the answer is known.
fn ask(
    known: &mut Known,
    settings: &Describe,
    step: Step,
    lines: &[&str],
    until: Instant,
) -> Result<Vec<Chosen>, String> {
    let question = question(settings, step, lines).to_string();
    if let Some((_, chosen)) = known.iter().find(|(asked, _)| *asked == question) {
        return Ok(chosen.clone());
    }
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err("there was too much to read".into());
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(left.min(TIMEOUT)))
        // It goes to the configured address and nowhere else.
        .proxy(None)
        .max_redirects(0)
        .build()
        .new_agent();
    let answer = agent
        .post(format!("{}/v1/chat/completions", settings.server))
        .header("Content-Type", "application/json")
        .send(&question);
    let mut answer = answer.map_err(|e| e.to_string())?;
    let body = answer.body_mut().with_config().limit(LONGEST_ANSWER);
    let body = body.read_to_string().map_err(|e| e.to_string())?;
    let chosen =
        understand(&body, step, lines.len()).ok_or("the model did not keep to the form")?;
    known.truncate(REMEMBERED - 1);
    known.push_front((question, chosen.clone()));
    Ok(chosen)
}

/// Reads all lines, in parts if there are many, and chooses from what is left of them.
fn read(known: &mut Known, settings: &Describe, lines: &[String]) -> Result<Vec<Chosen>, String> {
    let until = Instant::now() + TIMEOUT_ALL;
    let of = |numbers: &[usize]| -> Vec<&str> {
        numbers
            .iter()
            .filter_map(|i| lines.get(*i))
            .map(String::as_str)
            .collect()
    };
    let mut left: Vec<usize> = (0..lines.len()).collect();
    if left.len() > MOST_LINES {
        let parts = left.len().div_ceil(MOST_LINES);
        // What is left of all of them fits at once.
        let most = (MOST_LINES / parts).clamp(1, MOST_CHOSEN);
        let mut chosen = Vec::new();
        for part in left.chunks(MOST_LINES) {
            if part.len() <= most {
                chosen.extend(part);
                continue;
            }
            let some = ask(known, settings, Step::Which(most), &of(part), until)?;
            chosen.extend(some.iter().filter_map(|c| part.get(c.line - 1)));
        }
        left = chosen;
    }
    let told = ask(known, settings, Step::Tell, &of(&left), until)?;
    let told = told.into_iter().filter_map(|c| {
        let line = left.get(c.line - 1)? + 1;
        Some(Chosen { line, ..c })
    });
    Ok(told.collect())
}

async fn choose(
    app: &Shared,
    settings: Describe,
    lines: Vec<String>,
) -> Result<Vec<Chosen>, Failure> {
    let turn = tokio::time::timeout(TIMEOUT, app.summaries.0.clone().lock_owned());
    let busy = Failure(StatusCode::TOO_MANY_REQUESTS, "too many questions");
    let mut known = turn.await.map_err(|_| busy)?;
    // The turn belongs to the work: the model goes on even if whoever asked hangs up,
    // and the answer is there for the next time.
    let work = tokio::task::spawn_blocking(move || read(&mut known, &settings, &lines));
    let answer = work.await.unwrap_or_else(|e| Err(e.to_string()));
    answer.map_err(|e| {
        warn!("cannot sum up what happened: {e}");
        NOT_NOW
    })
}

/// The most important of the chosen events, from a time that has to be named. The list is
/// empty if there is too little to choose from.
pub async fn summary(
    State(app): State<Shared>,
    Extension(sight): Extension<Sight>,
    Query(wanted): Query<Wanted>,
) -> Result<Json<Value>, Failure> {
    let mut filter = wanted.filter(&sight)?;
    let (Some(from), Some(to)) = (filter.from_ms, filter.to_ms) else {
        return Err(BAD);
    };
    Period { from, to }.check(LONGEST_TIME_MS)?;
    if filter.before.is_some() || filter.after.is_some() {
        return Err(BAD);
    }
    let config = app.config();
    let Some(settings) = config.describe.clone() else {
        return Err(Failure(StatusCode::CONFLICT, "there is no language model"));
    };
    if filter.cameras.is_empty() {
        filter.cameras = config.cameras.iter().map(|c| c.name.clone()).collect();
    }
    (filter.hide_doubtful, filter.limit) = (true, MOST_EVENTS);
    let mut events = app.events.query(move |db| db.list(&filter)).await?;
    events.reverse();
    let (highlights, left_out) = highlights(&app, &config, settings, &events).await?;
    if highlights.is_empty() {
        return Ok(Json(json!({ "highlights": [] })));
    }
    let highlights: Vec<_> = highlights
        .iter()
        .map(|(text, event)| json!({ "text": text, "event": event }))
        .collect();
    Ok(Json(
        json!({ "highlights": highlights, "left_out": left_out }),
    ))
}

/// The most important of these events, the oldest first, each in some words, and whether
/// there were too many to read all. Nothing if there is too little to choose from.
pub(crate) async fn highlights(
    app: &Shared,
    config: &Config,
    settings: Describe,
    events: &[Event],
) -> Result<(Vec<(String, Event)>, bool), Failure> {
    let visits = visits(events);
    let left_out = visits.len() > MOST_READ || events.len() >= MOST_EVENTS as usize;
    let visits = fitting(visits);
    if visits.len() < FEWEST_LINES {
        return Ok((Vec::new(), left_out));
    }
    let chosen = choose(app, settings, lines(&visits, config)).await?;
    let events = chosen.iter().filter_map(|c| visits.get(c.line - 1));
    let events = events.map(|v| v.best.clone()).collect();
    let events = named(app, events).await;
    let texts = chosen.into_iter().map(|c| c.text);
    Ok((texts.zip(events).collect(), left_out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: i64, camera: &str, object: Object, start_ms: i64, text: &str) -> Event {
        let description = events::Description {
            text: text.into(),
            confirmed: true,
        };
        Event {
            id,
            camera: camera.into(),
            object,
            start_ms,
            last_ms: start_ms + 5_000,
            end_ms: Some(start_ms + 5_000),
            score: 0.5,
            best_ms: start_ms,
            area: events::Area::default(),
            zones: vec![],
            speed: None,
            description: (!text.is_empty()).then_some(description),
            recognised: events::Recognised::default(),
        }
    }

    fn config() -> Config {
        let text = "[storage]\nrecordings = \"/r\"\ndata = \"/d\"\n\
            [[camera]]\nname = \"gate\"\ntitle = \"Front gate\"\nmain = \"rtsp://10.0.0.1/a\"\n";
        Config::parse(text, |_| None).unwrap()
    }

    const MINUTE: i64 = 60_000;

    #[test]
    fn what_belongs_together_is_one_line() {
        let mut better = event(2, "gate", Object::Person, MINUTE, "A man in red.");
        better.score = 0.9;
        let events = [
            event(1, "gate", Object::Person, 0, "A man."),
            better,
            event(3, "gate", Object::Cat, 2 * MINUTE, "A cat."),
            event(4, "gate", Object::Cat, 3 * MINUTE, ""),
            event(5, "attic", Object::Person, 30 * MINUTE, "A woman."),
        ];
        let visits = visits(&events);
        assert_eq!(visits[0].best.id, 2);
        assert_eq!(
            lines(&visits, &config()),
            [
                "Front gate, person: A man in red.",
                "Front gate, cat: A cat.",
                "attic, person: A woman."
            ]
        );
    }

    #[test]
    fn people_stay_when_there_is_no_room() {
        let at = |i: i64| i * 20 * MINUTE;
        let mut events: Vec<_> = (0..400)
            .map(|i| event(i, "gate", Object::Cat, at(i), &"x".repeat(400)))
            .collect();
        events[7].last_ms += MINUTE;
        events.push(event(500, "gate", Object::Person, at(400), "A man."));
        let visits = fitting(visits(&events));
        assert_eq!(visits.len(), MOST_READ);
        assert!(visits.iter().any(|v| v.best.id == 7), "the longest");
        let lines = lines(&visits, &config());
        assert!(lines.iter().all(|l| l.chars().count() <= LONGEST_LINE));
        assert_eq!(lines[MOST_READ - 1], "Front gate, person: A man.");
    }

    #[test]
    fn a_strange_answer_does_no_harm() {
        let said = |content: &str| {
            json!({ "choices": [{ "message": { "content": content } }] }).to_string()
        };
        let one = |line: i64, text: &str| json!({ "line": line, "text": text });
        let list = json!({ "highlights": [
            one(3, "A\u{7} man\n comes."), one(1, &"c".repeat(5000)), one(3, "Again"),
            one(2, "A man comes"), one(0, "None"), one(4, "None"), one(2, " "),
        ] });
        let chosen = understand(&said(&list.to_string()), Step::Tell, 3).unwrap();
        let chosen: Vec<_> = chosen.iter().map(|c| (c.line, c.text.as_str())).collect();
        assert_eq!(
            chosen,
            [(1, &*"c".repeat(LONGEST_TEXT)), (3, "A man comes")]
        );
        for bad in [
            "",
            "no JSON",
            "{}",
            r#"{"highlights": [{"line": -1, "text": "a"}]}"#,
        ] {
            for step in [Step::Tell, Step::Which(4)] {
                assert_eq!(understand(&said(bad), step, 3), None, "{bad}");
            }
        }
        assert_eq!(understand("[]", Step::Tell, 3), None);
        let numbers = said(r#"{"lines": [3, 9, 0, 3, 1, 2]}"#);
        let numbers = understand(&numbers, Step::Which(2), 3).unwrap();
        assert_eq!(numbers.iter().map(|c| c.line).collect::<Vec<_>>(), [1, 3]);
    }
}
