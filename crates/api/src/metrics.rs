//! Measurements for Prometheus, taken from what the other processes report.

use std::collections::BTreeMap;
use std::fmt::{Display, Write as _};

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use events::{AnalyzerStatus, DetectState, DetectStatus, Events, Histogram};
use index::{CameraStatus, Index, RecorderStatus, State as RecordState};

use crate::code::Checked;
use crate::keys::Sent;
use crate::login::Sight;
use crate::{Connection, Failure, HEARTBEAT_MS, Shared, now_ms};

/// Text in the format of Prometheus. A metric is written with all its series.
struct Page {
    text: String,
}

impl Page {
    fn head(&mut self, name: &str, kind: &str, help: &str) {
        let app = config::APP_NAME;
        let _ = writeln!(self.text, "# HELP {app}_{name} {help}");
        let _ = writeln!(self.text, "# TYPE {app}_{name} {kind}");
    }

    /// Labels are names from the configuration or constants and need no escaping.
    fn line(&mut self, name: &str, labels: &[(&str, &str)], value: impl Display) {
        let labels: Vec<_> = labels.iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect();
        let labels = if labels.is_empty() {
            String::new()
        } else {
            format!("{{{}}}", labels.join(","))
        };
        let _ = writeln!(self.text, "{}_{name}{labels} {value}", config::APP_NAME);
    }

    fn single(&mut self, name: &str, kind: &str, help: &str, value: impl Display) {
        self.head(name, kind, help);
        self.line(name, &[], value);
    }

    fn cameras<T, V: Display>(
        &mut self,
        list: &BTreeMap<String, T>,
        (name, kind, help): (&str, &str, &str),
        value: impl Fn(&T) -> Option<V>,
    ) {
        self.head(name, kind, help);
        for (camera, status) in list {
            if let Some(value) = value(status) {
                self.line(name, &[("camera", camera)], value);
            }
        }
    }

    fn histogram(&mut self, name: &str, help: &str, h: &Histogram) {
        self.head(name, "histogram", help);
        let bucket = format!("{name}_bucket");
        let mut sum = 0;
        for (limit, count) in Histogram::LIMITS.iter().zip(&h.counts) {
            sum += count;
            self.line(&bucket, &[("le", &limit.to_string())], sum);
        }
        self.line(&bucket, &[("le", "+Inf")], h.count());
        self.line(&format!("{name}_sum"), &[], h.sum_s);
        self.line(&format!("{name}_count"), &[], h.count());
    }

    /// Those that run, from what they report themselves.
    fn processes(&mut self, list: &[(&str, machine::Process)]) {
        let name = "process_cpu_seconds_total";
        self.head(name, COUNTER, "Processor time of a process.");
        for (process, p) in list {
            self.line(name, &[("process", process)], p.cpu_ms as f64 / 1000.0);
        }
        let name = "process_memory_bytes";
        self.head(name, GAUGE, "Memory of a process.");
        for (process, p) in list {
            self.line(name, &[("process", process)], p.memory_bytes);
        }
    }

    fn card(&mut self, card: &machine::Card) {
        let bytes = |b: Option<u64>| b.map(|b| b as f64);
        for (name, help, value) in [
            ("gpu_busy_ratio", "Share of time the card works.", card.busy),
            (
                "gpu_decoder_busy_ratio",
                "Share of time it decodes.",
                card.decoder,
            ),
            (
                "gpu_memory_used_bytes",
                "Memory in use on the card.",
                bytes(card.memory_used),
            ),
            (
                "gpu_memory_bytes",
                "Memory of the card.",
                bytes(card.memory_total),
            ),
            (
                "gpu_temperature_celsius",
                "Temperature of the card.",
                card.temperature,
            ),
            ("gpu_power_watts", "Power the card takes.", card.watts),
        ] {
            if let Some(value) = value {
                self.single(name, GAUGE, help, value);
            }
        }
    }
}

const COUNTER: &str = "counter";
const GAUGE: &str = "gauge";

fn seconds(ms: i64) -> f64 {
    ms as f64 / 1000.0
}

fn recording(p: &mut Page, now: i64, r: &RecorderStatus, cameras: &BTreeMap<String, CameraStatus>) {
    let up = now - r.heartbeat_ms < HEARTBEAT_MS;
    p.single(
        "recorder_up",
        GAUGE,
        "Whether recording runs.",
        u8::from(up),
    );
    p.single(
        "recorder_start_time_seconds",
        GAUGE,
        "When recording started.",
        seconds(r.started_ms),
    );
    p.single(
        "recordings_free_bytes",
        GAUGE,
        "Free space for recordings.",
        r.free_bytes,
    );
    p.cameras(
        cameras,
        ("camera_recording", GAUGE, "Whether the camera is recorded."),
        |c| {
            Some(u8::from(
                up && c.state == RecordState::Recording && c.error.is_none(),
            ))
        },
    );
    p.cameras(
        cameras,
        (
            "camera_last_frame_timestamp_seconds",
            GAUGE,
            "When the last frame came.",
        ),
        |c| c.last_frame_ms.map(seconds),
    );
    p.cameras(
        cameras,
        (
            "camera_queued_bytes",
            GAUGE,
            "Received but not on the disk.",
        ),
        |c| Some(c.queued_bytes),
    );
    type Counter = (&'static str, &'static str, fn(&CameraStatus) -> u64);
    let counters: [Counter; 5] = [
        ("camera_frames_total", "Received frames.", |c| c.frames),
        ("camera_bytes_total", "Received video.", |c| c.bytes),
        (
            "camera_lost_packets_total",
            "Packets lost on the way.",
            |c| c.lost_packets,
        ),
        ("camera_connections_total", "Attempts to connect.", |c| {
            c.connections
        }),
        ("camera_write_errors_total", "Failed writes.", |c| {
            c.write_errors
        }),
    ];
    for (name, help, value) in counters {
        p.cameras(cameras, (name, COUNTER, help), |c| Some(value(c)));
    }
}

fn analysis(p: &mut Page, now: i64, a: &AnalyzerStatus, cameras: &BTreeMap<String, DetectStatus>) {
    let up = now - a.heartbeat_ms < HEARTBEAT_MS && a.error.is_none();
    p.single(
        "analyzer_up",
        GAUGE,
        "Whether the analysis runs.",
        u8::from(up),
    );
    p.single(
        "analyzer_start_time_seconds",
        GAUGE,
        "When the analysis started.",
        seconds(a.started_ms),
    );
    for (name, help, value) in [
        (
            "inferences_total",
            "Pictures seen by the model.",
            a.inferences,
        ),
        ("inference_batches_total", "Runs of the model.", a.batches),
        (
            "analyzer_lost_changes_total",
            "Changes of events that could not be stored.",
            a.lost_changes,
        ),
    ] {
        p.single(name, COUNTER, help, value);
    }
    let s = &a.search;
    p.single(
        "search_ready",
        GAUGE,
        "Whether questions are answered.",
        u8::from(up && s.ready && s.error.is_none()),
    );
    p.single(
        "search_waiting_pictures",
        GAUGE,
        "Pictures that cannot be searched yet.",
        s.waiting,
    );
    let name = "search_pictures_total";
    p.head(name, COUNTER, "Pictures prepared for searching.");
    for (result, value) in [
        ("understood", s.understood),
        ("unreadable", s.unreadable),
        ("dropped", s.dropped),
    ] {
        p.line(name, &[("result", result)], value);
    }
    p.single(
        "search_busy_seconds_total",
        COUNTER,
        "Time spent on pictures for searching.",
        s.seconds,
    );
    p.single(
        "search_questions_total",
        COUNTER,
        "Questions asked.",
        s.questions,
    );
    let d = &a.describe;
    if d.wanted {
        p.single(
            "describe_working",
            GAUGE,
            "Whether the language model answers.",
            u8::from(up && d.error.is_none()),
        );
        p.single(
            "describe_waiting_events",
            GAUGE,
            "Events that wait for a description.",
            d.waiting,
        );
        let name = "describe_events_total";
        p.head(name, COUNTER, "Events shown to the language model.");
        for (result, value) in [
            ("confirmed", d.described.saturating_sub(d.doubtful)),
            ("doubtful", d.doubtful),
            ("failed", d.failed),
        ] {
            p.line(name, &[("result", result)], value);
        }
        p.single(
            "describe_dropped_pictures_total",
            COUNTER,
            "Pictures thrown away because too many waited.",
            d.dropped,
        );
        p.single(
            "describe_busy_seconds_total",
            COUNTER,
            "Time spent waiting for the language model.",
            d.seconds,
        );
    }
    let r = &a.recognise;
    if r.wanted {
        p.single(
            "recognise_working",
            GAUGE,
            "Whether number plates, faces, cats or dogs are looked for.",
            u8::from(up && r.error.is_none()),
        );
        p.single(
            "recognise_looks_total",
            COUNTER,
            "Looks at events for a plate, a face, a cat or a dog.",
            r.looked,
        );
        let name = "recognise_found_total";
        p.head(name, COUNTER, "Looks after which there was something.");
        for (what, value) in [("face", r.faces), ("plate", r.plates), ("pet", r.pets)] {
            p.line(name, &[("what", what)], value);
        }
        p.single(
            "recognise_waiting",
            GAUGE,
            "Events nobody has looked at yet.",
            r.waiting,
        );
        p.single(
            "recognise_dropped_total",
            COUNTER,
            "Events that waited for too long to be looked at.",
            r.dropped,
        );
        p.single(
            "recognise_busy_seconds_total",
            COUNTER,
            "Time spent looking for plates, faces, cats and dogs.",
            r.seconds,
        );
    }
    p.histogram(
        "inference_seconds",
        "Time of one run of the model.",
        &a.inference,
    );
    p.histogram(
        "detection_stored_seconds",
        "From receiving a frame to storing what is in it.",
        &a.stored,
    );
    p.cameras(
        cameras,
        ("detect_running", GAUGE, "Whether the camera is analysed."),
        |c| {
            let running = c.state == DetectState::Running && c.error.is_none();
            Some(u8::from(up && running))
        },
    );
    p.cameras(
        cameras,
        (
            "camera_unusual",
            GAUGE,
            "Whether the camera shows something else than usual, as if covered or turned.",
        ),
        |c| Some(u8::from(c.unusual_ms.is_some())),
    );
    let name = "detect_frames_total";
    p.head(name, COUNTER, "Frames that got to a stage of the analysis.");
    for (camera, c) in cameras {
        for (stage, value) in [
            ("received", c.received),
            ("decoded", c.decoded),
            ("damaged", c.damaged),
            ("selected", c.selected),
            ("quiet", c.quiet),
            ("detected", c.detected),
        ] {
            p.line(name, &[("camera", camera), ("stage", stage)], value);
        }
    }
    let name = "detect_dropped_frames_total";
    p.head(
        name,
        COUNTER,
        "Frames the analysis had no time or memory for.",
    );
    for (camera, c) in cameras {
        for (reason, value) in [
            ("queue", c.dropped_queue),
            ("memory", c.dropped_memory),
            ("late", c.dropped_late),
            ("error", c.dropped_error),
        ] {
            p.line(name, &[("camera", camera), ("reason", reason)], value);
        }
    }
    type Counter = (&'static str, &'static str, fn(&DetectStatus) -> u64);
    let counters: [Counter; 3] = [
        ("detect_connections_total", "Attempts to connect.", |c| {
            c.connections
        }),
        ("detect_events_total", "Events that began.", |c| c.events),
        (
            "detect_light_changes_total",
            "Changes of light not taken for motion.",
            |c| c.light_changes,
        ),
    ];
    for (name, help, value) in counters {
        p.cameras(cameras, (name, COUNTER, help), |c| Some(value(c)));
    }
}

/// Programs cannot fill in a login form, so a name and password are also taken
/// with the request itself.
/// Tells what the sender may see.
async fn allowed(app: &Shared, connection: &Connection, headers: &HeaderMap) -> Option<Sight> {
    match app.keys.of(headers) {
        Sent::Known(key) if key.may(&Method::GET, "/metrics") => {
            app.keys.used(&key.name);
            return Some(key.sight());
        }
        Sent::Known(_) | Sent::Unknown => return None,
        Sent::Nothing => {}
    }
    if !app.logins.required() || app.logins.user(headers).is_some() {
        return Some(app.logins.sight(headers));
    }
    let (name, password) = crate::login::basic(headers)?;
    // Programs have no phone. Where a code is needed, they need a key.
    // Goes on without the sender, so that hanging up early leaves a line, too.
    let work = tokio::spawn(by_password(app.clone(), *connection, name, password));
    work.await.ok().flatten()
}

async fn by_password(
    app: Shared,
    connection: Connection,
    name: String,
    password: config::Secret,
) -> Option<Sight> {
    let (app, connection) = (&app, &connection);
    let checked = crate::check_password(app, connection, name.clone(), password, None).await;
    let right = checked == Checked::Right;
    if checked == Checked::NeedsCode {
        // Takes as long as a wrong password, so that nobody can try some here.
        tokio::time::sleep(crate::WRONG_COSTS).await;
    }
    let what = match checked {
        Checked::NeedsCode => Some("no code"),
        Checked::Wrong => Some(""),
        _ => None,
    };
    if let Some(what) = what {
        app.note(crate::login_entry(
            app,
            connection,
            &name,
            events::Deed::Refused,
            what,
        ));
    }
    right.then(|| app.logins.sight_of(Some(&name)))
}

pub async fn metrics(
    State(app): State<Shared>,
    connection: Connection,
    headers: HeaderMap,
) -> Response {
    let Some(sight) = allowed(&app, &connection, &headers).await else {
        let ask = [(header::WWW_AUTHENTICATE, "Basic realm=\"metrics\"")];
        return (ask, Failure(StatusCode::UNAUTHORIZED, "login required")).into_response();
    };
    if !sight.all() {
        let only = "only for people who may see all cameras";
        return Failure(StatusCode::FORBIDDEN, only).into_response();
    }
    let names: Vec<_> = app.cameras().iter().map(|c| c.name.clone()).collect();
    let run = move |index: &Index| {
        let cameras = names
            .iter()
            .map(|n| Ok((n.clone(), index.camera_status(n)?.unwrap_or_default())))
            .collect::<index::Result<BTreeMap<_, _>>>()?;
        Ok((index.recorder_status()?.unwrap_or_default(), cameras))
    };
    let now = now_ms();
    let mut page = Page {
        text: String::new(),
    };
    // A process that never ran is reported as one that does not run.
    let (recorder, cameras) = app.index.query(run).await.unwrap_or_default();
    recording(&mut page, now, &recorder, &cameras);
    let mut processes = vec![("api", machine::Process::own())];
    if now - recorder.heartbeat_ms < HEARTBEAT_MS {
        processes.push(("record", recorder.process));
    }
    if app.config().detect.enabled {
        let (analyzer, cameras) = app.events.query(Events::status).await.unwrap_or_default();
        analysis(&mut page, now, &analyzer, &cameras);
        if now - analyzer.heartbeat_ms < HEARTBEAT_MS {
            page.card(&analyzer.usage);
            processes.push(("analyze", analyzer.process));
        }
    }
    let config = app.config();
    let telling = config.cameras.iter().filter(|c| c.own_events.is_some());
    let telling: BTreeMap<_, _> = telling
        .map(|c| (c.name.clone(), app.listeners.of(&c.name).on))
        .collect();
    let help = "Whether the camera tells what it notices itself, where that is wanted.";
    page.cameras(&telling, ("camera_tells", GAUGE, help), |on| {
        Some(u8::from(*on))
    });
    page.processes(&processes);
    let kind = [(header::CONTENT_TYPE, "text/plain; version=0.0.4")];
    (kind, page.text).into_response()
}
