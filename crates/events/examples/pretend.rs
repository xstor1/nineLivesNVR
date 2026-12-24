//! Writes an event as the analysis would, to try what other programs make of it.
//!
//! `pretend EVENTS_DB` makes an empty database, `pretend EVENTS_DB CAMERA MS_AGO TEXT PICTURE`
//! adds a person with a description.

use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use config::Object;
use events::{Area, Change, Description, Event, Events, Recognised};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut db = Events::open(args.first().ok_or("which database?")?.as_ref())?;
    let [_, camera, ago, text, picture] = args.as_slice() else {
        return Ok(());
    };
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let start_ms = now - ago.parse::<i64>()?;
    let event = Event {
        id: now,
        camera: camera.clone(),
        object: Object::Person,
        start_ms,
        last_ms: start_ms,
        end_ms: Some(start_ms),
        score: 0.9,
        best_ms: start_ms,
        area: Area::default(),
        zones: Vec::new(),
        description: None,
        recognised: Recognised::default(),
    };
    let picture = std::fs::read(picture)?;
    db.apply(&[Change::Event(event), Change::Thumbnail(now, picture)])?;
    let (text, confirmed) = (text.clone(), true);
    db.described(now, Some(&Description { text, confirmed }), None)?;
    Ok(())
}
