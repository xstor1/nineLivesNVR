//! Writes an event as the analysis would, to try what other programs make of it.
//!
//! `pretend EVENTS_DB` makes an empty database, `pretend EVENTS_DB CAMERA MS_AGO TEXT PICTURE`
//! adds a person with a description. For what comes one after the other:
//! `EVENTS_DB begin CAMERA PICTURE [OBJECT]` tells the number of a new event, `EVENTS_DB enter ID ZONE`
//! lets it go into a zone, `EVENTS_DB inside ID ZONE…` tells in which it is now, `EVENTS_DB kind ID OBJECT` makes something else of it,
//! `EVENTS_DB runs CAMERA…` says that these are analysed for the next hour,
//! `EVENTS_DB back ID` lets it go on after its end, and `EVENTS_DB say ID TEXT yes|no` ends and describes it.

use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use config::Object;
use events::{
    AnalyzerStatus, Area, Change, Description, DetectState, DetectStatus, Event, Events, Recognised,
};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut db = Events::open(args.first().ok_or("which database?")?.as_ref())?;
    let words: Vec<_> = args.iter().skip(1).map(String::as_str).collect();
    let mut change = |id: &str, change: &dyn Fn(&mut Event)| -> Result<(), Box<dyn Error>> {
        let mut event = db.get(id.parse()?)?.ok_or("no such event")?;
        change(&mut event);
        Ok(db.apply(&[Change::Event(event)])?)
    };
    let mut object = Object::Person;
    let (camera, ago, text, picture) = match words[..] {
        ["begin", camera, picture] => (camera, "0", None, picture),
        ["begin", camera, picture, name] => {
            object = Object::from_name(name).ok_or("no such object")?;
            (camera, "0", None, picture)
        }
        ["enter", id, zone] => return change(id, &|e| e.zones.push(zone.into())),
        ["runs", ref cameras @ ..] => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
            let analyzer = AnalyzerStatus {
                heartbeat_ms: i64::try_from(now)? + 3_600_000,
                ..AnalyzerStatus::default()
            };
            let running = DetectStatus {
                state: DetectState::Running,
                ..DetectStatus::default()
            };
            let cameras = cameras.iter().map(|&c| (c.into(), running.clone()));
            return Ok(db.save_status(&analyzer, &cameras.collect::<Vec<_>>())?);
        }
        ["inside", id, ref zones @ ..] => {
            let zones = zones.iter().map(|&zone| zone.into()).collect();
            return Ok(db.apply(&[Change::Inside(id.parse()?, zones)])?);
        }
        ["kind", id, name] => {
            let object = Object::from_name(name).ok_or("no such object")?;
            return change(id, &|e| e.object = object);
        }
        ["back", id] => return change(id, &|e| e.end_ms = None),
        ["say", id, text, right] => {
            change(id, &|e| e.end_ms = Some(e.last_ms))?;
            return say(&mut db, id.parse()?, text, right == "yes");
        }
        [camera, ago, text, picture] => (camera, ago, Some(text), picture),
        _ => return Ok(()),
    };
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let start_ms = now - ago.parse::<i64>()?;
    let event = Event {
        id: now,
        camera: camera.into(),
        object,
        start_ms,
        last_ms: start_ms,
        end_ms: text.map(|_| start_ms),
        score: 0.9,
        best_ms: start_ms,
        area: Area::default(),
        zones: Vec::new(),
        speed: None,
        description: None,
        recognised: Recognised::default(),
    };
    let picture = std::fs::read(picture)?;
    db.apply(&[Change::Event(event), Change::Thumbnail(now, picture)])?;
    println!("{now}");
    text.map_or(Ok(()), |text| say(&mut db, now, text, true))
}

fn say(db: &mut Events, id: i64, text: &str, confirmed: bool) -> Result<(), Box<dyn Error>> {
    let text = text.into();
    db.described(id, Some(&Description { text, confirmed }), None)?;
    Ok(())
}
