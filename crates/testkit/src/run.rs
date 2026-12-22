//! Runs one scenario from starting the cameras to writing the report.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};

use crate::config::{Camera, Clips, FaultKind, Scenario, Sut};
use crate::detection::Watch;
use crate::docker::{self, Container};
use crate::frames::{SourceClip, output};
use crate::gaps::{self, Window};
use crate::monitor::Monitor;
use crate::report::{CameraReport, FaultReport, MAX_LOST_S, Report, summarize};
use crate::{collect, frigate, recordings};

const SAMPLE_EVERY: Duration = Duration::from_secs(2);
/// Time a recorder has to pick a camera up again before it counts as its fault.
const RECOVERY_S: f64 = 30.0;
/// Segments are hashed for this many cameras at a time.
const ANALYSIS_JOBS: usize = 4;
const FAKETIME_FILE: &str = "/tmp/faketime";

pub struct Options {
    pub clips: Clips,
    pub cameras: Vec<Camera>,
    pub scenario: Scenario,
    pub clips_dir: PathBuf,
    pub out: PathBuf,
    pub image: String,
    pub analyze_image: String,
    pub frigate_image: String,
    pub frigate_model: Option<PathBuf>,
    pub max_gb: f64,
    pub min_free_gb: f64,
    pub keep_recordings: bool,
}

/// Index of a fault, how long a camera needed to recover from it, and what was
/// lost before it if the recorder was killed.
type Recovery = Vec<(usize, Option<f64>, Option<f64>)>;

struct ActiveFault {
    kind: FaultKind,
    camera: Option<String>,
    start: f64,
    end: f64,
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

fn free_gb(dir: &Path) -> Result<f64> {
    let text = output(Command::new("df").args(["-B1", "--output=avail"]).arg(dir))?;
    let bytes: f64 = text.lines().nth(1).context("df output")?.trim().parse()?;
    Ok(bytes / 1e9)
}

fn used_gb(dir: &Path) -> Result<f64> {
    let text = output(Command::new("du").args(["-s", "-B1"]).arg(dir))?;
    let bytes: f64 = text
        .split_whitespace()
        .next()
        .context("du output")?
        .parse()?;
    Ok(bytes / 1e9)
}

fn hardware(monitor: &Monitor) -> Vec<String> {
    let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    let cpu = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name")?.split_once(": "));
    let threads = cpuinfo
        .lines()
        .filter(|l| l.starts_with("processor"))
        .count();
    vec![
        format!("CPU: {}, {threads} threads", cpu.map_or("unknown", |c| c.1)),
        format!(
            "GPU: {}",
            monitor.gpu_name().unwrap_or_else(|| "not measured".into())
        ),
        format!("Kernel: {}", read("/proc/sys/kernel/osrelease").trim()),
    ]
}

impl Options {
    fn expected_gb(&self) -> Result<f64> {
        let s = &self.scenario;
        let seconds = (s.warmup_s + s.duration_s + s.cooldown_s) as f64;
        let mut kbit = 0.0;
        for c in &self.cameras {
            kbit += f64::from(self.clips.encoding(&c.main)?.bitrate_k);
        }
        let all = kbit * seconds / 8e6;
        Ok(s.max_gb.map_or(all, |max| all.min(max)))
    }

    fn check_disk(&self) -> Result<()> {
        let free = free_gb(&self.out)?;
        ensure!(
            free >= self.min_free_gb,
            "only {free:.0} GB free, stopping to protect the disk"
        );
        let used = used_gb(&self.out)?;
        ensure!(
            used <= self.max_gb,
            "test data reached {used:.0} GB, limit is {}",
            self.max_gb
        );
        Ok(())
    }

    fn start_camera(&self, c: &Camera) -> Result<Container> {
        let container = Container::new(&c.name);
        let mut options = vec!["--network-alias".into(), c.name.clone()];
        options.extend(strings(&[
            "--init",
            "--cap-add",
            "NET_ADMIN",
            "--memory",
            "512m",
            "-v",
        ]));
        options.push(format!("{}:/clips:ro", self.clips_dir.display()));
        for (key, name) in [
            ("MAIN_FILE", Some(&c.main)),
            ("SUB_FILE", Some(&c.sub)),
            ("ALT_FILE", c.alt.as_ref()),
        ] {
            if let Some(name) = name {
                options.extend([
                    "-e".into(),
                    format!("{key}={}", self.clips.encoding(name)?.file()),
                ]);
            }
        }
        container.start(
            &options,
            &self.image,
            &strings(&["/testbed/camera/start.sh"]),
        )?;
        Ok(container)
    }

    fn nvr_config(&self) -> String {
        let mut text = "[storage]\nrecordings = \"/recordings\"\ndata = \"/data\"\n".to_owned();
        text += &format!("min_free_gb = {}\n", self.min_free_gb);
        if let Some(max) = self.scenario.max_gb {
            text += &format!("max_gb = {max}\n");
        }
        if let Some(analyze) = &self.scenario.analyze {
            text += &format!("\n[detect]\nfps = {:?}\n", analyze.fps);
        }
        for c in &self.cameras {
            text += &format!(
                "\n[[camera]]\nname = \"{0}\"\nmain = \"rtsp://{0}:8554/main\"\n\
                 sub = \"rtsp://{0}:8554/sub\"\ntransport = \"{1}\"\n",
                c.name,
                c.transport.as_str()
            );
        }
        text
    }

    fn start_recorder(&self, dir: &Path) -> Result<Container> {
        let container = Container::new("recorder");
        match self.scenario.sut {
            Sut::Reference => {
                let mut options = strings(&["--init", "--memory", "4g", "-v"]);
                options.push(format!("{}:/recordings", dir.display()));
                let moves_clock =
                    |f: &crate::config::Fault| matches!(f.kind, FaultKind::ClockStep { .. });
                let mut script = "exec /testbed/record.sh \"$@\"".to_owned();
                if self.scenario.fault.iter().any(moves_clock) {
                    script = format!(
                        "echo +0 > {FAKETIME_FILE}; export FAKETIME_TIMESTAMP_FILE={FAKETIME_FILE} \
                         FAKETIME_NO_CACHE=1 FAKETIME_DONT_FAKE_MONOTONIC=1  \
                         FFMPEG_PRELOAD=/usr/local/lib/libfaketime.so.1; {script}"
                    );
                }
                let mut args = vec!["bash".into(), "-c".into(), script, "record".into()];
                args.extend(
                    self.cameras
                        .iter()
                        .map(|c| format!("{}:{}", c.name, c.transport.as_str())),
                );
                container.start(&options, &self.image, &args)?;
            }
            Sut::Nvr => {
                let config = self.out.join("nvr.toml");
                let data = self.out.join("nvr-data");
                fs::write(&config, self.nvr_config())?;
                fs::create_dir_all(&data)?;
                let mut options = strings(&["--init", "--memory", "4g"]);
                for mount in [
                    format!("{}:/recordings", dir.display()),
                    format!("{}:/data", data.display()),
                    format!("{}:/etc/nvr/nvr.toml:ro", config.display()),
                ] {
                    options.extend(["-v".into(), mount]);
                }
                let script = format!(
                    "echo +0 > {FAKETIME_FILE}; exec env FAKETIME_TIMESTAMP_FILE={FAKETIME_FILE} \
                     FAKETIME_NO_CACHE=1 FAKETIME_DONT_FAKE_MONOTONIC=1 \
                     LD_PRELOAD=/usr/local/lib/libfaketime.so.1 nvr record"
                );
                container.start(&options, &self.image, &strings(&["sh", "-c", &script]))?;
            }
            Sut::Frigate => {
                let model = self
                    .frigate_model
                    .as_ref()
                    .context("--frigate-model is required")?;
                let config = dir.join("config");
                fs::create_dir_all(&config)?;
                fs::write(
                    config.join("config.yml"),
                    frigate::config(&self.cameras, &self.clips)?,
                )?;
                let media = dir.join("media");
                fs::create_dir_all(&media)?;
                let mut options =
                    strings(&["--memory", "16g", "--shm-size", "2g", "--gpus", "all"]);
                for mount in [
                    format!("{}:/config", config.display()),
                    format!("{}:/media/frigate", media.display()),
                    format!("{}:/model.onnx:ro", model.display()),
                ] {
                    options.extend(["-v".into(), mount]);
                }
                container.start(&options, &self.frigate_image, &[])?;
            }
        }
        Ok(container)
    }

    /// Uses the configuration written for the recorder.
    fn start_analyzer(&self, dir: &Path) -> Result<Option<Container>> {
        let Some(analyze) = &self.scenario.analyze else {
            return Ok(None);
        };
        let container = Container::new("analyzer");
        let mut options = strings(&["--init", "--memory", "4g", "--gpus", "all", "--user", "0"]);
        options.extend(strings(&[
            "-e",
            "NVIDIA_DRIVER_CAPABILITIES=compute,video,utility",
        ]));
        for mount in [
            format!("{}:/recordings:ro", dir.display()),
            format!("{}:/data", self.out.join("nvr-data").display()),
            format!(
                "{}:/etc/nvr/nvr.toml:ro",
                self.out.join("nvr.toml").display()
            ),
        ] {
            options.extend(["-v".into(), mount]);
        }
        let mut args = strings(&["analyze"]);
        if analyze.capacity {
            args.push("--every-picture".into());
        }
        container.start(&options, &self.analyze_image, &args)?;
        Ok(Some(container))
    }
}

/// Starts (`on`) or ends a fault.
fn switch(
    kind: &FaultKind,
    camera: Option<&Container>,
    recorder: &Container,
    analyzer: Option<&Container>,
    on: bool,
) -> Result<()> {
    let camera = || camera.context("fault without a camera");
    let shell = |c: &Container, script: String| c.exec(&["sh", "-c", &script]).map(drop);
    match (kind, on) {
        (FaultKind::Outage { .. }, true) => camera()?.action(&["stop", "-t", "1"]),
        (FaultKind::Outage { .. }, false) => camera()?.action(&["start"]),
        (FaultKind::Freeze { .. }, true) => camera()?.action(&["pause"]),
        (FaultKind::Freeze { .. }, false) => camera()?.action(&["unpause"]),
        (FaultKind::Restart, true) => camera()?.action(&["restart", "-t", "1"]),
        (FaultKind::Restart, false) => Ok(()),
        (FaultKind::PacketLoss { percent, .. }, _) => {
            let loss = if on {
                format!(" {percent}%")
            } else {
                String::new()
            };
            shell(camera()?, format!("/testbed/camera/start.sh link{loss}"))
        }
        (FaultKind::ResolutionChange { .. }, _) => {
            let profile = if on { "alt" } else { "default" };
            shell(
                camera()?,
                format!("echo {profile} > /tmp/profile-main; kill $(cat /tmp/publisher-main.pid)"),
            )
        }
        (FaultKind::Kill, true) => {
            recorder.action(&["kill", "-s", "KILL"])?;
            recorder.action(&["start"])
        }
        (FaultKind::KillAnalyzer, true) => {
            let analyzer = analyzer.context("no analysis to kill")?;
            analyzer.action(&["kill", "-s", "KILL"])?;
            analyzer.action(&["start"])
        }
        (FaultKind::Kill | FaultKind::KillAnalyzer, false) => Ok(()),
        (FaultKind::ClockStep { offset_s, .. }, _) => {
            let offset = if on { *offset_s } else { 0 };
            // In one step: libfaketime ends the process if it finds the file empty.
            let script = format!(
                "echo {offset:+} > {FAKETIME_FILE}.new && mv {FAKETIME_FILE}.new {FAKETIME_FILE}"
            );
            shell(recorder, script)
        }
    }
}

pub fn run(options: &Options) -> Result<bool> {
    let expected = options.expected_gb()?;
    ensure!(
        expected <= options.max_gb,
        "scenario needs about {expected:.0} GB, limit is {} GB",
        options.max_gb
    );
    fs::create_dir_all(&options.out)?;
    options.check_disk()?;
    docker::remove_all()?;
    docker::ensure_network()?;
    let result = execute(options);
    // Most needed when the test failed, so not only after a complete run.
    for name in ["recorder", "analyzer"] {
        if let Ok(log) = Container::new(name).logs() {
            fs::write(options.out.join(format!("{name}.log")), log)?;
        }
    }
    let cleanup = docker::remove_all();
    let passed = result?;
    cleanup?;
    Ok(passed)
}

fn execute(options: &Options) -> Result<bool> {
    let scenario = &options.scenario;
    let recording_dir = options.out.join("recordings");
    fs::create_dir_all(&recording_dir)?;

    if scenario.sut != Sut::Nvr {
        return measure(options, &recording_dir, || Ok(BTreeMap::new()));
    }
    let mut cameras = Vec::new();
    for c in &options.cameras {
        cameras.push((c.name.clone(), options.clips.encoding(&c.main)?.codec));
    }
    let ended = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let collector = scope.spawn(|| collect::collect(&recording_dir, &cameras, &ended));
        let result = measure(options, &recording_dir, || {
            ended.store(true, Ordering::SeqCst);
            match collector.join() {
                Ok(collected) => Ok(collected),
                Err(_) => bail!("reading the recordings failed"),
            }
        });
        ended.store(true, Ordering::SeqCst);
        result
    })
}

type AllCollected = BTreeMap<String, collect::Collected>;

fn measure(
    options: &Options,
    recording_dir: &Path,

    collected: impl FnOnce() -> Result<AllCollected>,
) -> Result<bool> {
    let scenario = &options.scenario;
    println!("starting {} cameras", options.cameras.len());
    let mut cameras = BTreeMap::new();
    for c in &options.cameras {
        cameras.insert(c.name.as_str(), options.start_camera(c)?);
    }
    sleep(Duration::from_secs(3));
    let recorder = options.start_recorder(recording_dir)?;
    let analyzer = options.start_analyzer(recording_dir)?;
    println!("warming up for {} s", scenario.warmup_s);
    sleep(Duration::from_secs(scenario.warmup_s));
    ensure!(recorder.running()?, "the recorder stopped during warm-up");
    let analyzer_stopped = || match &analyzer {
        Some(a) => a.running().map(|running| !running),
        None => Ok(false),
    };
    ensure!(!analyzer_stopped()?, "the analysis stopped during warm-up");

    let clock = Instant::now();
    let start = now();
    let mut monitor = Monitor::new(&options.out.join("metrics.csv"), clock)?;
    monitor.watch(
        "cameras",
        cameras.values().map(Container::id).collect::<Result<_>>()?,
    );
    monitor.watch("recorder", vec![recorder.id()?]);
    if let Some(analyzer) = &analyzer {
        monitor.watch("analyzer", vec![analyzer.id()?]);
    }
    let events_db = options.out.join("nvr-data/events.db");
    let mut detection = Watch::default();
    let mut detection_stopped = false;

    let mut events: Vec<(u64, usize, bool)> = Vec::new();
    for (i, f) in scenario.fault.iter().enumerate() {
        events.push((f.at_s, i, true));
        events.push((f.at_s + f.kind.duration_s(), i, false));
    }
    events.sort_by_key(|e| (e.0, !e.2));
    let mut events = events.into_iter().peekable();
    let mut faults: BTreeMap<usize, ActiveFault> = BTreeMap::new();
    let mut recorder_stopped = false;

    let mut round = 0u64;

    println!("measuring for {} s", scenario.duration_s);
    while clock.elapsed().as_secs() < scenario.duration_s {
        while let Some((_, i, on)) = events.next_if(|e| e.0 <= clock.elapsed().as_secs()) {
            let fault = &scenario.fault[i];
            let camera = fault.camera.as_deref().and_then(|c| cameras.get(c));
            let who = fault.camera.as_deref().unwrap_or(match fault.kind {
                FaultKind::KillAnalyzer => "analyzer",
                _ => "recorder",
            });
            let word = if on { "begins" } else { "ends" };
            println!(
                "{:>5} s  {} {who} {word}",
                clock.elapsed().as_secs(),
                fault.kind.label()
            );
            let before = now();
            if fault.kind == FaultKind::KillAnalyzer && on {
                detection.killed(before);
            }
            switch(&fault.kind, camera, &recorder, analyzer.as_ref(), on)
                .with_context(|| format!("{} on {who}", fault.kind.label()))?;
            let active = faults.entry(i).or_insert_with(|| ActiveFault {
                kind: fault.kind.clone(),
                camera: fault.camera.clone(),
                start: before,
                end: before,
            });
            active.end = now();
        }
        monitor.sample()?;
        if analyzer.is_some() {
            detection.look(&events_db, now());
        }
        if round.is_multiple_of(5) {
            options.check_disk()?;
            recorder_stopped |= !recorder.running()?;
            detection_stopped |= analyzer_stopped()?;
            if scenario.sut == Sut::Frigate {
                let stats = recorder.exec(&["curl", "-s", "-m", "3", "localhost:5000/api/stats"]);
                for (metric, value) in frigate::stats(&stats.unwrap_or_default()) {
                    monitor.record("recorder", metric, value)?;
                }
            }
        }
        round += 1;
        let next = SAMPLE_EVERY * u32::try_from(round).unwrap_or(u32::MAX);
        sleep(next.saturating_sub(clock.elapsed()));
    }
    let end = now();
    println!("letting the recorder finish for {} s", scenario.cooldown_s);
    sleep(Duration::from_secs(scenario.cooldown_s));
    recorder_stopped |= !recorder.running()?;
    detection_stopped |= analyzer_stopped()?;
    if let Some(analyzer) = &analyzer {
        analyzer.action(&["stop", "-t", "30"])?;
    }
    recorder.action(&["stop", "-t", "30"])?;
    let recorded_gb = used_gb(recording_dir)?;

    println!("comparing recordings with the source");
    let faults: Vec<_> = faults.into_values().collect();
    let (cameras, faults) = compare(options, recording_dir, &collected()?, (start, end), &faults)?;
    let vram = ("analyzer".to_owned(), "vram_mb".to_owned());
    let vram = monitor.series.get(&vram).cloned().unwrap_or_default();
    let detection = scenario.analyze.as_ref().map(|a| {
        let max = vram.into_iter().fold(0.0, f64::max);
        detection.report(a.capacity, end - start, Some(max), detection_stopped)
    });
    let report = Report {
        scenario: scenario.name.clone(),
        recorder: match scenario.sut {
            Sut::Reference => "FFmpeg reference recorder (checks the test environment)".into(),
            Sut::Frigate => format!("Frigate, {}", options.frigate_image),
            Sut::Nvr if detection.is_some() => "nvr record and nvr analyze".into(),
            Sut::Nvr => "nvr record".into(),
        },
        command: std::env::args().collect::<Vec<_>>().join(" "),
        hardware: hardware(&monitor),
        start,
        duration_s: scenario.duration_s,
        recorded_gb,
        recorder_stopped,
        faults,
        cameras,
        detection,
        resources: summarize(&monitor.series),
    };
    report.write(&options.out)?;
    println!("\n{}", report.markdown()?);
    if !options.keep_recordings {
        fs::remove_dir_all(recording_dir)?;
    }
    Ok(report.passed())
}

fn compare(
    options: &Options,
    dir: &Path,
    collected: &AllCollected,
    period: (f64, f64),
    faults: &[ActiveFault],
) -> Result<(Vec<CameraReport>, Vec<FaultReport>)> {
    let slack = faults
        .iter()
        .map(|f| match f.kind {
            FaultKind::ClockStep { offset_s, .. } => offset_s.unsigned_abs() as f64,
            _ => 0.0,
        })
        .fold(0.0, f64::max);

    let one = |c: &Camera| -> Result<(CameraReport, Recovery)> {
        let main = options.clips.encoding(&c.main)?;
        let mut clips = Vec::new();
        for name in [Some(&c.main), c.alt.as_ref()].into_iter().flatten() {
            let e = options.clips.encoding(name)?;
            clips.push(SourceClip::read(
                &options.clips_dir.join(e.file()),
                e.codec,
            )?);
        }
        let empty = collect::Collected::default();
        let from_disk;
        let (frames, segments, unreadable_segments) = match options.scenario.sut {
            Sut::Nvr => {
                let c = collected.get(&c.name).unwrap_or(&empty);
                (&c.frames, c.segments, c.unreadable)
            }
            sut => {
                let list = if sut == Sut::Frigate {
                    recordings::frigate(&dir.join("media"), &c.name)?
                } else {
                    recordings::reference(&dir.join(&c.name))?
                };
                let (frames, unreadable) = recordings::read(&list, main.codec);
                from_disk = frames;
                (&from_disk, list.len(), unreadable)
            }
        };
        let own = |f: &ActiveFault| f.camera.as_deref().is_none_or(|name| name == c.name);
        let windows: Vec<_> = faults
            .iter()
            // Nothing on the side of the analysis may excuse a gap.
            .filter(|f| own(f) && f.kind != FaultKind::KillAnalyzer)
            .map(|f| Window {
                // What a killed recorder loses is limited separately.
                start: f.start
                    - if f.kind == FaultKind::Kill {
                        MAX_LOST_S
                    } else {
                        1.0
                    },
                // Recording can only resume at a keyframe.
                end: f.end + RECOVERY_S + main.gop_s(),
                label: f.kind.label().into(),
                // The others name files by the time of arrival.
                reverses_time: options.scenario.sut != Sut::Nvr
                    || matches!(f.kind, FaultKind::ClockStep { .. }),
            })
            .collect();
        let analysis = gaps::analyze(&clips, frames, period, slack, &windows);
        let recovery = faults
            .iter()
            .enumerate()
            // Moving the clock does not interrupt the cameras.
            .filter(|(_, f)| {
                own(f)
                    && !matches!(
                        f.kind,
                        FaultKind::ClockStep { .. } | FaultKind::KillAnalyzer
                    )
            })
            .map(|(i, f)| {
                let lost = (f.kind == FaultKind::Kill).then(|| gaps::lost_before(frames, f.start));
                (i, gaps::recovery(&clips, frames, f.end), lost)
            })
            .collect();
        let camera = c.name.clone();
        Ok((
            CameraReport {
                camera,
                segments,
                unreadable_segments,
                analysis,
            },
            recovery,
        ))
    };

    let queue = Mutex::new(options.cameras.iter());
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..ANALYSIS_JOBS {
            scope.spawn(|| {
                while let Some(c) = queue.lock().ok().and_then(|mut q| q.next()) {
                    let result = one(c).with_context(|| format!("camera {}", c.name));
                    if let Ok(mut done) = done.lock() {
                        done.push(result);
                    }
                }
            });
        }
    });
    let Ok(done) = done.into_inner() else {
        bail!("analysis failed")
    };
    let done = done.into_iter().collect::<Result<Vec<_>>>()?;
    ensure!(
        done.len() == options.cameras.len(),
        "analysis did not cover all cameras"
    );

    let mut reports = Vec::new();
    let mut recovery: BTreeMap<usize, Option<f64>> = BTreeMap::new();
    let mut lost: BTreeMap<usize, f64> = BTreeMap::new();
    for (report, times) in done {
        reports.push(report);
        for (i, time, before) in times {
            if let Some(before) = before {
                let worst = lost.entry(i).or_insert(before);
                *worst = worst.max(before);
            }
            // The slowest camera counts; one that never came back beats them all.
            let worst = recovery.entry(i).or_insert(Some(0.0));
            *worst = worst.zip(time).map(|(a, b)| a.max(b));
        }
    }
    reports.sort_by(|a, b| a.camera.cmp(&b.camera));
    let faults = faults
        .iter()
        .enumerate()
        .map(|(i, f)| FaultReport {
            kind: f.kind.label().into(),
            camera: f.camera.clone(),
            start: f.start,
            end: f.end,
            recovery_s: recovery.get(&i).copied().flatten(),
            lost_before_s: lost.get(&i).copied(),
        })
        .collect();
    Ok((reports, faults))
}
