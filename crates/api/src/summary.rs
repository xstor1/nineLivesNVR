//! What was worth knowing in a time, chosen by the language model.
//!
//! Made only when somebody asks. The model gets the descriptions of events and
//! no pictures, so this takes a second or two and no further memory. It chooses
//! lines and shortens them. Time and camera come from the event: in free text
//! the model made one person of two.

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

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
/// It may be busy with an event. Nobody reads on for longer than this.
const TIMEOUT: Duration = Duration::from_secs(30);
const LONGEST_ANSWER: u64 = 1 << 20;
const LONGEST_TEXT: usize = 100;
const MOST_CHOSEN: usize = 4;
const LONGEST_TIME_MS: i64 = 8 * DAY_MS;
const MOST_EVENTS: u32 = 500;
/// The model that is installed reads 4096 tokens. A line has 90 at most.
const MOST_LINES: usize = 32;
const LONGEST_LINE: usize = 240;
/// The same kind of object on the same camera is told once in this time.
const TOGETHER_MS: i64 = 600_000;
const REMEMBERED: usize = 50;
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
    visits.truncate(MOST_LINES);
    visits.sort_by_key(|v| v.start_ms);
    visits
}

/// What the model gets to read.
fn lines(visits: &[Visit], config: &Config) -> String {
    let line = |(i, v): (usize, &Visit)| {
        let Event { camera, object, .. } = v.best;
        let known = config.cameras.iter().find(|c| c.name == *camera);
        let title = known.map_or(camera, |c| &c.title);
        let text = v.text().unwrap_or_default();
        let line = format!("{}. {title}, {}: {text}", i + 1, object.name());
        line.chars().take(LONGEST_LINE).collect::<String>()
    };
    let lines: Vec<_> = visits.iter().enumerate().map(line).collect();
    lines.join("\n")
}

fn question(settings: &Describe, lines: &str) -> Value {
    let one = json!({
        "type": "object",
        "properties": {
            "line": { "type": "integer", "minimum": 1, "maximum": lines.lines().count() },
            "text": { "type": "string", "maxLength": LONGEST_TEXT },
        },
        "required": ["line", "text"],
        "additionalProperties": false,
    });
    let list = json!({ "type": "array", "minItems": 1, "maxItems": MOST_CHOSEN, "items": one });
    let schema = json!({
        "type": "object",
        "properties": { "highlights": list },
        "required": ["highlights"],
        "additionalProperties": false,
    });
    let mut question = json!({
        "messages": [
            { "role": "system", "content": INSTRUCTIONS },
            { "role": "user", "content": lines },
        ],
        "temperature": 0,
        // Room for the longest texts, or the end of the answer would be missing.
        "max_tokens": 400,
        "response_format": {
            "type": "json_schema",
            "json_schema": { "name": "highlights", "strict": true, "schema": schema },
        },
        "chat_template_kwargs": { "enable_thinking": false },
    });
    if let Some(model) = &settings.model {
        question["model"] = model.as_str().into();
    }
    question
}

/// The answer comes from outside. Lines that do not exist are left out.
fn understand(answer: &str, count: usize) -> Option<Vec<Chosen>> {
    #[derive(Deserialize)]
    struct Said {
        highlights: Vec<Chosen>,
    }
    let answer: Value = serde_json::from_str(answer).ok()?;
    let said = answer["choices"][0]["message"]["content"].as_str()?;
    let said: Said = serde_json::from_str(said).ok()?;
    let mut chosen: Vec<Chosen> = Vec::new();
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

fn ask(settings: &Describe, lines: &str) -> Result<Vec<Chosen>, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // It goes to the configured address and nowhere else.
        .proxy(None)
        .max_redirects(0)
        .build()
        .new_agent();
    let answer = agent
        .post(format!("{}/v1/chat/completions", settings.server))
        .header("Content-Type", "application/json")
        .send(question(settings, lines).to_string());
    let mut answer = answer.map_err(|e| e.to_string())?;
    let body = answer.body_mut().with_config().limit(LONGEST_ANSWER);
    let body = body.read_to_string().map_err(|e| e.to_string())?;
    understand(&body, lines.lines().count())
        .ok_or_else(|| "the model did not keep to the form".into())
}

async fn choose(app: &Shared, settings: Describe, lines: String) -> Result<Vec<Chosen>, Failure> {
    let turn = tokio::time::timeout(TIMEOUT, app.summaries.0.clone().lock_owned());
    let busy = Failure(StatusCode::TOO_MANY_REQUESTS, "too many questions");
    let mut known = turn.await.map_err(|_| busy)?;
    if let Some((_, chosen)) = known.iter().find(|(asked, _)| *asked == lines) {
        return Ok(chosen.clone());
    }
    // The turn belongs to the work: the model goes on even if whoever asked hangs up,
    // and the answer is there for the next time.
    let work = tokio::task::spawn_blocking(move || {
        let chosen = ask(&settings, &lines)?;
        known.truncate(REMEMBERED - 1);
        known.push_front((lines, chosen.clone()));
        Ok::<_, String>(chosen)
    });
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
    let visits = visits(&events);
    let left_out = visits.len() > MOST_LINES || events.len() >= MOST_EVENTS as usize;
    let visits = fitting(visits);
    if visits.len() < FEWEST_LINES {
        return Ok(Json(json!({ "highlights": [] })));
    }
    let chosen = choose(&app, settings, lines(&visits, &config)).await?;
    let events = chosen.iter().filter_map(|c| visits.get(c.line - 1));
    let events = events.map(|v| v.best.clone()).collect();
    let events = named(&app, events).await;
    let texts = chosen.iter().map(|c| &c.text);
    let highlights: Vec<_> = texts
        .zip(events)
        .map(|(text, event)| json!({ "text": text, "event": event }))
        .collect();
    Ok(Json(
        json!({ "highlights": highlights, "left_out": left_out }),
    ))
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
            "1. Front gate, person: A man in red.\n\
             2. Front gate, cat: A cat.\n\
             3. attic, person: A woman."
        );
    }

    #[test]
    fn people_stay_when_there_is_no_room() {
        let at = |i: i64| i * 20 * MINUTE;
        let mut events: Vec<_> = (0..200)
            .map(|i| event(i, "gate", Object::Cat, at(i), &"x".repeat(400)))
            .collect();
        events[7].last_ms += MINUTE;
        events.push(event(500, "gate", Object::Person, at(200), "A man."));
        let visits = fitting(visits(&events));
        assert_eq!(visits.len(), MOST_LINES);
        assert!(visits.iter().any(|v| v.best.id == 7), "the longest");
        let text = lines(&visits, &config());
        assert!(text.lines().all(|l| l.chars().count() <= LONGEST_LINE));
        assert!(text.ends_with("32. Front gate, person: A man."));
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
        let chosen = understand(&said(&list.to_string()), 3).unwrap();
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
            assert_eq!(understand(&said(bad), 3), None, "{bad}");
        }
        assert_eq!(understand("[]", 3), None);
    }
}
