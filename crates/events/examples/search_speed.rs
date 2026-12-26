//! Measures how long a search takes in a database of random vectors.
//!
//!     search_speed DIRECTORY EVENTS PICTURES_PER_EVENT WIDTH

use std::path::Path;
use std::time::Instant;

use events::{Area, Change, Event, Events, Filter};

type Problem = Box<dyn std::error::Error>;

/// Good enough to fill vectors with something that differs.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1 << 24) as f32 - 0.5
    }
    fn vector(&mut self, width: usize) -> Vec<f32> {
        (0..width).map(|_| self.next()).collect()
    }
}

fn main() -> Result<(), Problem> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [directory, count, pictures, width] = words.as_slice() else {
        return Err("DIRECTORY EVENTS PICTURES_PER_EVENT WIDTH".into());
    };
    let (count, pictures, width) = (count.parse::<i64>()?, pictures.parse()?, width.parse()?);
    let path = Path::new(directory).join("speed.db");
    let mut random = Random(88_172_645_463_325_252);
    let mut events = Events::open(&path)?;
    for part in 0..(count + 999) / 1000 {
        let mut changes = Vec::new();
        for id in part * 1000 + 1..=((part + 1) * 1000).min(count) {
            changes.push(Change::Event(Event {
                id,
                camera: format!("cam{}", id % 16),
                object: config::Object::Person,
                start_ms: id * 60_000,
                last_ms: id * 60_000 + 5000,
                end_ms: Some(id * 60_000 + 5000),
                score: 0.8,
                best_ms: id * 60_000,
                area: Area::default(),
                zones: vec![],
                speed: None,
                description: None,
                recognised: events::Recognised::default(),
            }));
            changes.extend((0..pictures).map(|_| Change::Picture(id, false, vec![0])));
        }
        events.apply(&changes)?;
        loop {
            let waiting = events.pictures(1000)?;
            if waiting.is_empty() {
                break;
            }
            let made: Vec<_> = waiting
                .into_iter()
                .map(|p| (p, Some(random.vector(width))))
                .collect();
            events.understood(&made)?;
        }
    }
    drop(events);
    let size = std::fs::metadata(&path)?.len() >> 20;
    println!("{count} events with {pictures} vectors of {width}: {size} MB");
    let all = Filter {
        limit: 60,
        ..Filter::default()
    };
    let camera = Filter {
        cameras: vec!["cam3".into()],
        ..all.clone()
    };
    let day = Filter {
        from_ms: Some((count - 1440) * 60_000),
        ..all.clone()
    };
    let events = Events::open_read_only(&path)?;
    for (name, filter) in [
        ("first", &all),
        ("all", &all),
        ("one of 16 cameras", &camera),
        ("the last 1440 events", &day),
    ] {
        let question = random.vector(width);
        let started = Instant::now();
        let found = events.find(filter, &question)?.len();
        println!("{name}: {found} found in {:?}", started.elapsed());
    }
    Ok(())
}
