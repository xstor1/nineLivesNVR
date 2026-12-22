//! Runs one scenario from starting the cameras to writing the report.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};

use crate::config::{Camera, Clips, FaultKind, Scenario, Sut};
use crate::docker::{self, Container};
use crate::frames::{SourceClip, output};
use crate::gaps::{self, Window};
use crate::monitor::Monitor;
use crate::report::{CameraReport, FaultReport, Report, summarize};
use crate::{frigate, recordings};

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
    pub frigate_image: String,
    pub frigate_model: Option<PathBuf>,
    pub max_gb: f64,
    pub min_free_gb: f64,
    pub keep_recordings: bool,
}

/// Index of a fault and how long a camera needed to recover from it.
type Recovery = Vec<(usize, Option<f64>)>;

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
        Ok(kbit * seconds / 8e6)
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
}

/// Starts (`on`) or ends a fault.
fn switch(
    kind: &FaultKind,
    camera: Option<&Container>,
    recorder: &Container,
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
        (FaultKind::ClockStep { offset_s, .. }, _) => {
            let offset = if on { *offset_s } else { 0 };
            shell(recorder, format!("echo {offset:+} > {FAKETIME_FILE}"))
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
    let cleanup = docker::remove_all();
    let passed = result?;
    cleanup?;
    Ok(passed)
}

fn execute(options: &Options) -> Result<bool> {
    let scenario = &options.scenario;
    let recording_dir = options.out.join("recordings");
    fs::create_dir_all(&recording_dir)?;

    println!("starting {} cameras", options.cameras.len());
    let mut cameras = BTreeMap::new();
    for c in &options.cameras {
        cameras.insert(c.name.as_str(), options.start_camera(c)?);
    }
    sleep(Duration::from_secs(3));
    let recorder = options.start_recorder(&recording_dir)?;
    println!("warming up for {} s", scenario.warmup_s);
    sleep(Duration::from_secs(scenario.warmup_s));
    ensure!(recorder.running()?, "the recorder stopped during warm-up");

    let clock = Instant::now();
    let start = now();
    let mut monitor = Monitor::new(&options.out.join("metrics.csv"), clock)?;
    monitor.watch(
        "cameras",
        cameras.values().map(Container::id).collect::<Result<_>>()?,
    );
    monitor.watch("recorder", vec![recorder.id()?]);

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
            let who = fault.camera.as_deref().unwrap_or("recorder");
            let word = if on { "begins" } else { "ends" };
            println!(
                "{:>5} s  {} {who} {word}",
                clock.elapsed().as_secs(),
                fault.kind.label()
            );
            let before = now();
            switch(&fault.kind, camera, &recorder, on)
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
        if round.is_multiple_of(5) {
            options.check_disk()?;
            recorder_stopped |= !recorder.running()?;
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
    recorder.action(&["stop", "-t", "30"])?;
    fs::write(options.out.join("recorder.log"), recorder.logs()?)?;
    let recorded_gb = used_gb(&recording_dir)?;

    println!("comparing recordings with the source");
    let faults: Vec<_> = faults.into_values().collect();
    let (cameras, faults) = compare(options, &recording_dir, (start, end), &faults)?;
    let report = Report {
        scenario: scenario.name.clone(),
        recorder: match scenario.sut {
            Sut::Reference => "FFmpeg reference recorder (checks the test environment)".into(),
            Sut::Frigate => format!("Frigate, {}", options.frigate_image),
        },
        command: std::env::args().collect::<Vec<_>>().join(" "),
        hardware: hardware(&monitor),
        start,
        duration_s: scenario.duration_s,
        recorded_gb,
        recorder_stopped,
        faults,
        cameras,
        resources: summarize(&monitor.series),
    };
    report.write(&options.out)?;
    println!("\n{}", report.markdown()?);
    if !options.keep_recordings {
        fs::remove_dir_all(&recording_dir)?;
    }
    Ok(report.passed())
}

fn compare(
    options: &Options,
    dir: &Path,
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
        let segments = match options.scenario.sut {
            Sut::Reference => recordings::reference(&dir.join(&c.name))?,
            Sut::Frigate => recordings::frigate(&dir.join("media"), &c.name)?,
        };
        let (frames, unreadable_segments) = recordings::read(&segments, main.codec);
        let own = |f: &ActiveFault| f.camera.as_deref().is_none_or(|name| name == c.name);
        let windows: Vec<_> = faults
            .iter()
            .filter(|f| own(f))
            .map(|f| Window {
                start: f.start - 1.0,
                // Recording can only resume at a keyframe.
                end: f.end + RECOVERY_S + main.gop_s(),
                label: f.kind.label().into(),
            })
            .collect();
        let analysis = gaps::analyze(&clips, &frames, period, slack, &windows);
        let known = |hash| clips.iter().any(|clip| clip.hashes.contains(hash));
        let recovery = faults
            .iter()
            .enumerate()
            // Moving the clock does not interrupt the cameras.
            .filter(|(_, f)| own(f) && !matches!(f.kind, FaultKind::ClockStep { .. }))
            .map(|(i, f)| {
                let back = frames.iter().find(|x| x.time >= f.end && known(&x.hash));
                (i, back.map(|x| x.time - f.end))
            })
            .collect();
        let camera = c.name.clone();
        let segments = segments.len();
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
    for (report, times) in done {
        reports.push(report);
        for (i, time) in times {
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
        })
        .collect();
    Ok((reports, faults))
}
