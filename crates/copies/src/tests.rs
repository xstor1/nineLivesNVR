use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};

use config::Secret;
use events::{Area, Bookmark, Change, Event};

use super::*;

/// 10:00 in UTC.
const T0: i64 = 1_798_020_000_000;
const LOGIN: &str = "Basic bnZyOmh1bnRlcjI=";

/// A small WebDAV server. A real one is asked by `a_real_server_takes_copies`.
struct Server {
    root: tempfile::TempDir,
    url: String,
    /// Answers with this instead of storing a file.
    refuses: Arc<AtomicU16>,
    /// So many files have space.
    room: Arc<AtomicU16>,
    /// Anything larger is refused with 413.
    largest: Arc<AtomicUsize>,
}

fn serve() -> Server {
    let root = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/dav", listener.local_addr().unwrap());
    let refuses = Arc::new(AtomicU16::new(0));
    let room = Arc::new(AtomicU16::new(u16::MAX));
    let largest = Arc::new(AtomicUsize::new(usize::MAX));
    let (dir, refused, space) = (root.path().to_owned(), refuses.clone(), room.clone());
    let limit = largest.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            let mut from = BufReader::new(stream.try_clone().unwrap());
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                if from.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                lines.push(line.trim().to_owned());
            }
            let Some(first) = lines.first() else { continue };
            let header = |name: &str| {
                let mut found = lines.iter().filter_map(|l| l.split_once(": "));
                found
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|h| h.1)
            };
            let mut body = vec![0; header("content-length").map_or(0, |n| n.parse().unwrap())];
            if from.read_exact(&mut body).is_err() {
                continue;
            }
            let (method, path) = first.split_once(' ').unwrap();
            let path = path.split(' ').next().unwrap().trim_matches('/');
            let there = dir.join(path);
            let (status, answer) = if header("authorization") == Some(LOGIN) {
                let full = method == "PUT"
                    && path.ends_with(".mp4")
                    && recordings(&dir).len() >= space.load(Ordering::Relaxed).into();
                let refused = if full {
                    507
                } else if body.len() > limit.load(Ordering::Relaxed) {
                    413
                } else {
                    refused.load(Ordering::Relaxed)
                };
                answer(method, &there, &body, refused)
            } else {
                (401, String::new())
            };
            let length = answer.len();
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{answer}"
            )
            .unwrap();
        }
    });
    Server {
        root,
        url,
        refuses,
        room,
        largest,
    }
}

fn answer(method: &str, path: &Path, body: &[u8], refused: u16) -> (u16, String) {
    let parent = path.parent().is_some_and(Path::is_dir);
    let status = match method {
        "PUT" if refused > 0 => refused,
        "PUT" if !parent => 409,
        "PUT" => std::fs::write(path, body).map_or(500, |()| 201),
        "MKCOL" if path.exists() => 405,
        "MKCOL" if !parent => 409,
        "MKCOL" => std::fs::create_dir(path).map_or(500, |()| 201),
        "DELETE" if path.is_dir() => std::fs::remove_dir_all(path).map_or(500, |()| 204),
        "DELETE" => std::fs::remove_file(path).map_or(404, |()| 204),
        "PROPFIND" => match std::fs::read_dir(path) {
            Ok(entries) => {
                let all = "<d:response><d:href>x</d:href></d:response>".repeat(entries.count() + 1);
                return (
                    207,
                    format!("<d:multistatus xmlns:d=\"DAV:\">{all}</d:multistatus>"),
                );
            }
            Err(_) => 404,
        },
        _ => 405,
    };
    (status, String::new())
}

struct Fixture {
    dir: tempfile::TempDir,
    config: Config,
    index: Index,
    events: Events,
    next: i64,
}

fn settings(url: &str) -> Copies {
    Copies {
        enabled: true,
        url: url.to_owned(),
        username: Some("nvr".into()),
        password: Some(Secret::new("hunter2")),
        keep_days: 30.0,
        max_mbit: 10_000.0,
    }
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display();
        let text = format!("[storage]\nrecordings='{root}/rec'\ndata='{root}'");
        let config = Config::parse(&text, |_| None).unwrap();
        Self {
            index: Index::open(&config.storage.recorder_db()).unwrap(),
            events: Events::open(&config.storage.events_db()).unwrap(),
            config,
            dir,
            next: 1,
        }
    }

    /// Files of ten seconds each.
    fn record(&mut self, camera: &str, from_ms: i64, count: i64) {
        self.record_with(camera, from_ms, count, |_| ());
    }

    fn record_with(
        &mut self,
        camera: &str,
        from_ms: i64,
        count: i64,
        change: impl Fn(&mut Segment),
    ) {
        for n in 0..count {
            let mut s = Segment {
                camera: camera.into(),
                start_ms: from_ms + n * 10_000,
                duration_ms: 10_000,
                media_start: 1 + n * 900_000,
                media_duration: 900_000,
                bytes: 1000,
                init_len: 100,
                key: true,
                done: true,
                ..Segment::default()
            };
            change(&mut s);
            self.index.save([&s]).unwrap();
            let file = s.path(&self.config.storage.recordings);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            // It may have more at the end than what can be used.
            let mut content = s.start_ms.to_string().into_bytes();
            content.resize(s.bytes as usize + 24, b'v');
            std::fs::write(file, content).unwrap();
        }
    }

    fn see(&mut self, camera: &str, from_ms: i64, to_ms: i64) {
        let event = Event {
            id: self.next,
            camera: camera.into(),
            object: config::Object::Person,
            start_ms: from_ms,
            last_ms: to_ms,
            end_ms: Some(to_ms),
            score: 0.9,
            best_ms: from_ms,
            area: Area::default(),
            zones: Vec::new(),
            speed: None,
            description: None,
            recognised: events::Recognised::default(),
        };
        self.next += 1;
        self.events.apply(&[Change::Event(event)]).unwrap();
    }

    fn copier(&self, settings: Copies, now_ms: i64) -> Result<Copier, String> {
        Copier::new(&self.config, settings, now_ms, Duration::ZERO)
    }
}

/// How long the program runs if the clock is right.
fn up(copier: &Copier, now_ms: i64) -> Duration {
    let (before, up) = copier.clock.before;
    up + Duration::from_millis((now_ms - before).max(0).unsigned_abs())
}

/// Until there is nothing more to do.
fn work(copier: &mut Copier, f: &Fixture, now_ms: i64) {
    let mut steps = 0;
    while copier.step(&f.config, now_ms, up(copier, now_ms)).unwrap() {
        steps += 1;
        assert!(steps < 10_000, "it never ends");
    }
}

/// The starts of all copies of a camera, in seconds after T0.
fn copied(server: &Server, camera: &str) -> Vec<i64> {
    recordings(&server.root.path().join("dav").join(camera))
}

fn recordings(directory: &Path) -> Vec<i64> {
    let mut found = Vec::new();
    let mut directories = vec![directory.to_owned()];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).into_iter().flatten() {
            let path = entry.unwrap().path();
            match index::start_from_path(&path) {
                Some(start) => found.push((start - T0) / 1000),
                None => directories.push(path),
            }
        }
    }
    found.sort_unstable();
    found
}

#[test]
fn what_matters_is_copied_as_it_is() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 30);
    f.record("yard", T0, 30);
    f.see("gate", T0 + 101_000, T0 + 109_000);
    let mut marks = Bookmarks::open(&f.config.storage.bookmarks_db()).unwrap();
    let mark = Bookmark {
        camera: "yard".into(),
        start_ms: T0 + 206_000,
        end_ms: T0 + 206_000,
        text: "Doorbell".into(),
        ..Bookmark::default()
    };
    marks.add(&mark, 0).unwrap();
    let now = T0 + 300_000;
    let mut copier = f.copier(settings(&server.url), now).unwrap();
    work(&mut copier, &f, now);
    // Five seconds before and after belong to it.
    assert_eq!(copied(&server, "gate"), [90, 100, 110]);
    assert_eq!(copied(&server, "yard"), [200, 210]);
    let path = place_of("gate", T0 + 100_000);
    let copy = std::fs::read(server.root.path().join("dav").join(&path)).unwrap();
    let original = std::fs::read(f.dir.path().join("rec").join(&path)).unwrap();
    assert_eq!(copy, original[..1000]);
    assert_eq!(copier.sum, (5000, Some(T0 + 90_000)));

    // It goes on, and only what is new is sent.
    server.refuses.store(500, Ordering::Relaxed);
    assert_eq!(copier.step(&f.config, now, up(&copier, now)), Ok(false));
    server.refuses.store(0, Ordering::Relaxed);
    f.see("gate", T0 + 111_000, T0 + 128_000);
    work(&mut copier, &f, now);
    assert_eq!(copied(&server, "gate"), [90, 100, 110, 120, 130]);
}

#[test]
fn after_an_outage_the_latest_comes_first_and_nothing_is_missing() {
    let (server, mut f) = (serve(), Fixture::new());
    let mut copier = f.copier(settings(&server.url), T0).unwrap();
    work(&mut copier, &f, T0);
    // Away for five hours, with something every hour.
    server.refuses.store(503, Ordering::Relaxed);
    for hour in 0..5 {
        f.record("gate", T0 + hour * HOUR_MS, 12);
        let start = T0 + hour * HOUR_MS + 51_000;
        f.see("gate", start, start + 5_000);
    }
    let now = T0 + 4 * HOUR_MS + 120_000;
    let error = copier.step(&f.config, now, up(&copier, now)).unwrap_err();
    assert!(error.contains("503"), "{error}");
    drop(copier);
    server.refuses.store(0, Ordering::Relaxed);
    // The program was started again in the meantime.
    let mut copier = f.copier(settings(&server.url), now).unwrap();
    copier.step(&f.config, now, up(&copier, now)).unwrap();
    let first = copied(&server, "gate");
    assert!(first.ends_with(&[4 * 3600 + 40, 4 * 3600 + 50, 4 * 3600 + 60]));
    assert!(first[0] > 2 * 3600, "{first:?}");
    work(&mut copier, &f, now);
    let all = (0..5).flat_map(|h| [40, 50, 60].map(|s| h * 3600 + s));
    assert_eq!(copied(&server, "gate"), all.collect::<Vec<_>>());
    assert_eq!(copier.settled_ms, now - SETTLED_MS);
}

#[test]
fn old_copies_go_and_what_others_put_there_stays() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 3);
    f.see("gate", T0 + 6_000, T0 + 24_000);
    let week = Copies {
        keep_days: 7.0,
        ..settings(&server.url)
    };
    let mut copier = f.copier(week, T0 + 60_000).unwrap();
    work(&mut copier, &f, T0 + 60_000);
    assert_eq!(copied(&server, "gate"), [0, 10, 20]);
    let hour = server.root.path().join("dav").join(place_of("gate", T0));
    let hour = hour.parent().unwrap();
    std::fs::write(hour.join("mine.txt"), "").unwrap();
    f.record("gate", T0 + DAY_MS, 1);
    f.see("gate", T0 + DAY_MS + 6_000, T0 + DAY_MS + 7_000);
    work(&mut copier, &f, T0 + DAY_MS + 60_000);
    work(&mut copier, &f, T0 + 7 * DAY_MS + 60_000);
    assert_eq!(copied(&server, "gate"), [DAY_MS / 1000]);
    assert!(hour.join("mine.txt").exists());
    work(&mut copier, &f, T0 + 9 * DAY_MS);
    assert_eq!(copier.sum, (0, None));
    let days = std::fs::read_dir(server.root.path().join("dav/gate")).unwrap();
    assert_eq!(days.count(), 1, "an empty day is left");
}

#[test]
fn a_full_place_gives_up_the_oldest() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 50);
    f.see("gate", T0 + 6_000, T0 + 490_000);
    let mut copier = f.copier(settings(&server.url), T0 + 600_000).unwrap();
    work(&mut copier, &f, T0 + 600_000);
    assert_eq!(copied(&server, "gate").len(), 50);
    f.record("gate", T0 + 700_000, 1);
    f.see("gate", T0 + 706_000, T0 + 707_000);
    server.room.store(50, Ordering::Relaxed);
    let now = T0 + 720_000;
    work(&mut copier, &f, now);
    // Those that made space do not come back in place of later ones.
    let left: Vec<_> = (20..50).map(|n| n * 10).chain([700]).collect();
    assert_eq!(copied(&server, "gate"), left);

    // Somebody else has filled it. That is no reason to give up everything.
    f.record("gate", T0 + 800_000, 1);
    f.see("gate", T0 + 806_000, T0 + 807_000);
    server.refuses.store(507, Ordering::Relaxed);
    for _ in 0..5 {
        let now = T0 + 820_000;
        let error = copier.step(&f.config, now, up(&copier, now)).unwrap_err();
        assert_eq!(error, "there is no space left");
    }
    assert_eq!(copied(&server, "gate").len(), 11);
    server.refuses.store(0, Ordering::Relaxed);
    work(&mut copier, &f, T0 + 820_000);
    assert_eq!(copied(&server, "gate").last(), Some(&800));
}

#[test]
fn there_is_no_space_for_what_is_older_than_everything_there() {
    let (server, mut f) = (serve(), Fixture::new());
    let mut copier = f.copier(settings(&server.url), T0).unwrap();
    for hour in 0..4 {
        f.record("gate", T0 + hour * HOUR_MS, 3);
        f.see(
            "gate",
            T0 + hour * HOUR_MS + 6_000,
            T0 + hour * HOUR_MS + 24_000,
        );
    }
    server.room.store(4, Ordering::Relaxed);
    let now = T0 + 3 * HOUR_MS + 60_000;
    work(&mut copier, &f, now);
    let last = 3 * 3600;
    let there = copied(&server, "gate");
    assert_eq!(there, [last - 3580, last, last + 10, last + 20]);
    assert_eq!(copier.settled_ms, now - SETTLED_MS);
}

#[test]
fn a_file_that_is_gone_holds_up_nobody() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 40);
    f.see("gate", T0 + 6_000, T0 + 390_000);
    for n in 15..40 {
        let path = place_of("gate", T0 + n * 10_000);
        let path = f.dir.path().join("rec").join(path);
        if n % 2 == 0 {
            std::fs::remove_file(path).unwrap();
        } else {
            // Shorter than the index says.
            std::fs::write(path, "v").unwrap();
        }
    }
    let now = T0 + 400_000;
    let mut copier = f.copier(settings(&server.url), now).unwrap();
    work(&mut copier, &f, now);
    let there = copied(&server, "gate");
    let whole: Vec<_> = (0..15).map(|n| n * 10).collect();
    assert_eq!(there[..15], whole);
    assert_eq!(copier.sum.0, 15_000);
}

#[test]
fn a_mistake_shows_at_once_and_tells_no_secret() {
    let (server, f) = (serve(), Fixture::new());
    let wrong = Copies {
        password: Some(Secret::new("hunter3")),
        ..settings(&server.url)
    };
    let error = f.copier(wrong, T0).map(|_| ()).unwrap_err();
    assert!(error.contains("name or the password"), "{error}");
    let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
    let gone = settings(&format!("http://{}/hunter4", nobody.unwrap()));
    let error = f.copier(gone, T0).map(|_| ()).unwrap_err();
    assert_eq!(error, "the server cannot be reached");
    f.copier(settings(&server.url), T0).unwrap();
    let note = server.root.path().join("dav").join(NOTE);
    let note = std::fs::read_to_string(note).unwrap();
    assert!(note.contains(config::TITLE), "{note}");
    // Directories that somebody has entered are made, however many are missing.
    let deep = settings(&format!("{}/a/b/c/", server.url));
    f.copier(deep, T0).unwrap();
    assert!(server.root.path().join("dav/a/b/c").join(NOTE).exists());
}

#[test]
fn another_place_begins_with_nothing() {
    let (one, two, mut f) = (serve(), serve(), Fixture::new());
    f.record("gate", T0, 1);
    f.see("gate", T0 + 6_000, T0 + 7_000);
    let now = T0 + 60_000;
    for server in [&one, &two] {
        let mut copier = f.copier(settings(&server.url), now).unwrap();
        work(&mut copier, &f, now);
        assert_eq!(copied(server, "gate"), [0]);
    }
}

#[test]
fn a_clock_that_runs_ahead_deletes_nothing_and_hides_nothing() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 1);
    f.see("gate", T0 + 6_000, T0 + 7_000);
    let mut copier = f.copier(settings(&server.url), T0 + 20_000).unwrap();
    work(&mut copier, &f, T0 + 20_000);
    let minutes = |n: u64| Duration::from_secs(60 * n);
    let year = 365 * DAY_MS;
    for n in 1..9 {
        let now = T0 + year + n * MINUTE_MS;
        while copier.step(&f.config, now, minutes(n as u64)).unwrap() {}
    }
    assert_eq!(copied(&server, "gate"), [0]);
    // It is right again, and something from an hour ago was missed.
    f.record("gate", T0 + HOUR_MS, 1);
    f.see("gate", T0 + HOUR_MS + 6_000, T0 + HOUR_MS + 7_000);
    let now = T0 + 2 * HOUR_MS;
    while copier.step(&f.config, now, minutes(120)).unwrap() {}
    assert_eq!(copied(&server, "gate"), [0, 3600]);

    // The same if the program begins with a wrong clock.
    let mut copier = f.copier(settings(&server.url), T0 + year).unwrap();
    while copier.step(&f.config, T0 + year, minutes(1)).unwrap() {}
    assert_eq!(copied(&server, "gate"), [0, 3600]);
    // After a day nobody doubts it any more.
    let day = T0 + year + DAY_MS;
    while copier.step(&f.config, day, minutes(1500)).unwrap() {}
    assert_eq!(copied(&server, "gate"), [0; 0]);
    // It was wrong after all.
    f.record("gate", now, 1);
    f.see("gate", now + 6_000, now + 7_000);
    let later = now + HOUR_MS;
    while copier.step(&f.config, later, minutes(1501)).unwrap() {}
    assert_eq!(copied(&server, "gate").last(), Some(&7200));
}

#[test]
fn a_file_that_is_finished_late_is_not_forgotten() {
    let (server, mut f) = (serve(), Fixture::new());
    let mut copier = f.copier(settings(&server.url), T0).unwrap();
    work(&mut copier, &f, T0);
    // The power went off while it was written.
    f.record_with("gate", T0 + 10_000, 1, |s| s.done = false);
    f.see("gate", T0 + 16_000, T0 + 17_000);
    let now = T0 + HOUR_MS;
    work(&mut copier, &f, now);
    assert!(copied(&server, "gate").is_empty());
    f.record("gate", T0 + 10_000, 1);
    work(&mut copier, &f, now + 2 * SETTLE_EVERY_MS);
    assert_eq!(copied(&server, "gate"), [10]);
}

#[test]
fn a_file_that_the_server_refuses_holds_up_nobody() {
    let (server, mut f) = (serve(), Fixture::new());
    let mut copier = f.copier(settings(&server.url), T0).unwrap();
    work(&mut copier, &f, T0);
    f.record("gate", T0, 9);
    f.record_with("gate", T0 + 50_000, 1, |s| s.bytes = 5000);
    f.see("gate", T0 + 6_000, T0 + 84_000);
    server.largest.store(4000, Ordering::Relaxed);
    let now = T0 + HOUR_MS;
    work(&mut copier, &f, now);
    assert_eq!(copied(&server, "gate"), [0, 10, 20, 30, 40, 60, 70, 80]);
    let said = copier.refusal().unwrap();
    assert!(said.contains("(413)"), "{said}");
    // It is tried again, but not all the time.
    server.largest.store(usize::MAX, Ordering::Relaxed);
    work(&mut copier, &f, now + 20_000);
    assert_eq!(copied(&server, "gate").len(), 8);
    work(&mut copier, &f, now + 2 * SETTLE_EVERY_MS);
    assert_eq!(copied(&server, "gate").len(), 9);
    assert_eq!(copier.refusal(), None);
    assert_eq!(
        copier.settled_ms,
        now + 2 * SETTLE_EVERY_MS - SETTLED_MS,
        "it goes on from there"
    );
}

#[test]
fn a_file_that_is_never_taken_is_given_up_after_a_day() {
    let (server, mut f) = (serve(), Fixture::new());
    let mut copier = f.copier(settings(&server.url), T0).unwrap();
    f.record_with("gate", T0, 1, |s| s.bytes = 5000);
    f.see("gate", T0 + 6_000, T0 + 7_000);
    server.largest.store(4000, Ordering::Relaxed);
    work(&mut copier, &f, T0 + HOUR_MS);
    assert_eq!(copier.settled_ms, T0);
    assert!(copier.refusal().is_some());
    let now = T0 + 25 * HOUR_MS;
    work(&mut copier, &f, now);
    assert_eq!(copier.refusal(), None);
    assert_eq!(copier.settled_ms, now - SETTLED_MS);
}

#[test]
fn old_copies_go_even_if_no_new_one_can_be_made() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 1);
    f.see("gate", T0 + 6_000, T0 + 7_000);
    let mut copier = f.copier(settings(&server.url), T0 + 20_000).unwrap();
    work(&mut copier, &f, T0 + 20_000);
    let now = T0 + 31 * DAY_MS;
    f.record("gate", now - 20_000, 1);
    f.see("gate", now - 14_000, now - 13_000);
    server.refuses.store(503, Ordering::Relaxed);
    let error = copier.step(&f.config, now, up(&copier, now)).unwrap_err();
    assert!(error.contains("503"), "{error}");
    assert!(copied(&server, "gate").is_empty());
}

#[test]
fn an_old_moment_that_is_marked_now_is_copied_too() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 6);
    f.see("gate", T0 + 46_000, T0 + 47_000);
    let now = T0 + 5 * HOUR_MS;
    let mut copier = f.copier(settings(&server.url), now).unwrap();
    work(&mut copier, &f, now);
    assert!(copied(&server, "gate").is_empty(), "it was before");
    let mut marks = Bookmarks::open(&f.config.storage.bookmarks_db()).unwrap();
    let mark = Bookmark {
        camera: "gate".into(),
        start_ms: T0 + 16_000,
        end_ms: T0 + 16_000,
        text: "That was the parcel".into(),
        ..Bookmark::default()
    };
    marks.add(&mark, 0).unwrap();
    // Not the event that is as old.
    work(&mut copier, &f, now + 3 * SETTLE_EVERY_MS);
    assert_eq!(copied(&server, "gate"), [10, 20]);
}

#[test]
fn events_are_copied_even_if_nobody_can_read_the_bookmarks() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 1);
    f.see("gate", T0 + 6_000, T0 + 7_000);
    let marks = f.config.storage.bookmarks_db();
    std::fs::write(&marks, vec![0x55; 8192]).unwrap();
    let now = T0 + 20_000;
    let mut copier = f.copier(settings(&server.url), now).unwrap();
    work(&mut copier, &f, now);
    assert_eq!(copied(&server, "gate"), [0]);
    assert!(copier.refusal().unwrap().contains("marked"));
    std::fs::remove_file(&marks).unwrap();
    work(&mut copier, &f, now);
    assert_eq!(copier.refusal(), None);
}

#[test]
fn a_file_whose_time_was_corrected_is_there_once() {
    let (server, mut f) = (serve(), Fixture::new());
    f.record("gate", T0, 3);
    f.see("gate", T0 - 60_000, T0 + 60_000);
    let now = T0 + 40_000;
    let mut copier = f.copier(settings(&server.url), now).unwrap();
    work(&mut copier, &f, now);
    assert_eq!(copied(&server, "gate"), [0, 10, 20]);
    // The recorder found out that all of it began seven seconds earlier.
    let old = f.index.between("gate", T0, T0 + 30_000).unwrap();
    f.index.remove(&old).unwrap();
    f.record("gate", T0 - 7_000, 3);
    work(&mut copier, &f, now);
    assert_eq!(copied(&server, "gate"), [-7, 3, 13]);
    assert_eq!(copier.sum.0, 3000);
}

#[test]
fn only_a_long_trouble_is_told() {
    let state = State::default();
    state.change(|p| {
        p.on = true;
        p.error = Some("the server cannot be reached".into());
        p.failing_since_ms = Some(T0);
    });
    assert_eq!(state.trouble(T0 + MINUTE_MS), None);
    assert!(state.trouble(T0 + TOLD_MS).is_some());
    assert_eq!(state.shown()["error"], "the server cannot be reached");
    state.change(|p| *p = Progress::default());
    assert_eq!(
        (state.trouble(T0 + TOLD_MS), state.shown()),
        (None, Value::Null)
    );
}

/// `NVR_DAV_URL` is an empty directory of a server, `NVR_DAV_FILES` the same on this
/// computer. The name is `nvr` and the password `hunter2`.
#[test]
#[ignore = "needs a WebDAV server"]
fn a_real_server_takes_copies() {
    let url = std::env::var("NVR_DAV_URL").unwrap();
    let files = PathBuf::from(std::env::var("NVR_DAV_FILES").unwrap());
    let mut f = Fixture::new();
    f.record("gate", T0, 5);
    f.see("gate", T0 + 6_000, T0 + 44_000);
    let now = T0 + 60_000;
    // The directory itself is made as well.
    let place = settings(&format!("{url}/cameras/home"));
    let wrong = Copies {
        password: Some(Secret::new("hunter3")),
        ..place.clone()
    };
    let error = f.copier(wrong, now).map(|_| ()).unwrap_err();
    assert!(error.contains("(401)"), "{error}");
    let mut copier = f.copier(place, now).unwrap();
    work(&mut copier, &f, now);
    let there = |n: i64| {
        files
            .join("cameras/home")
            .join(place_of("gate", T0 + n * 10_000))
    };
    for n in 0..5 {
        let original = place_of("gate", T0 + n * 10_000);
        let original = std::fs::read(f.dir.path().join("rec").join(original)).unwrap();
        assert_eq!(std::fs::read(there(n)).unwrap(), original[..1000]);
    }
    std::fs::write(there(0).with_file_name("mine.txt"), "").unwrap();
    work(&mut copier, &f, T0 + 31 * DAY_MS);
    assert!(!there(0).exists());
    assert!(there(0).with_file_name("mine.txt").exists());
    std::fs::remove_file(there(0).with_file_name("mine.txt")).unwrap();

    // Without it nothing is left of a day.
    f.record("yard", T0 + 32 * DAY_MS, 1);
    f.see("yard", T0 + 32 * DAY_MS + 6_000, T0 + 32 * DAY_MS + 7_000);
    work(&mut copier, &f, T0 + 32 * DAY_MS + 60_000);
    let yard = files.join("cameras/home/yard");
    assert_eq!(std::fs::read_dir(&yard).unwrap().count(), 1);
    work(&mut copier, &f, T0 + 63 * DAY_MS);
    assert_eq!(std::fs::read_dir(&yard).unwrap().count(), 0);
}
