//! Clip, camera and scenario definitions, validated on load.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde::de::DeserializeOwned;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    H264,
    H265,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clips {
    pub base_url: String,
    pub source: Vec<Source>,
    pub encoding: Vec<Encoding>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    pub file: String,
    pub sha256: String,
    pub start_s: u32,
    pub duration_s: u32,
}

/// One prepared file. `gop` is the keyframe distance in frames.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Encoding {
    pub name: String,
    pub source: String,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_k: u32,
    pub gop: u32,
}

impl Encoding {
    pub fn file(&self) -> String {
        format!("{}.mp4", self.name)
    }
    pub fn gop_s(&self) -> f64 {
        f64::from(self.gop) / f64::from(self.fps)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Tcp,
    Udp,
}

impl Transport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub name: String,
    pub main: String,
    pub sub: String,
    /// Encoding the main stream switches to for the resolution fault.
    pub alt: Option<String>,
    #[serde(default)]
    pub transport: Transport,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraFile {
    camera: Vec<Camera>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sut {
    /// FFmpeg segment recorder used to check the test environment itself.
    Reference,
    /// Separate Frigate instance, for comparison.
    Frigate,
    /// `nvr record` from this repository.
    Nvr,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FaultKind {
    /// Camera is switched off and later on again.
    Outage {
        duration_s: u64,
    },
    /// Camera keeps its connections open but sends nothing.
    Freeze {
        duration_s: u64,
    },
    PacketLoss {
        duration_s: u64,
        percent: u8,
    },
    Restart,
    /// Main stream switches to the `alt` encoding and back.
    ResolutionChange {
        duration_s: u64,
    },
    /// Wall clock seen by the recorder jumps by `offset_s` and later returns.
    ClockStep {
        duration_s: u64,
        offset_s: i64,
    },
    /// The recorder is killed without a chance to clean up and started again.
    Kill,
    /// The same for the analysis. Recording must not notice.
    KillAnalyzer,
}

impl FaultKind {
    pub fn duration_s(&self) -> u64 {
        match self {
            Self::Outage { duration_s }
            | Self::Freeze { duration_s }
            | Self::PacketLoss { duration_s, .. }
            | Self::ResolutionChange { duration_s }
            | Self::ClockStep { duration_s, .. } => *duration_s,
            Self::Restart | Self::Kill | Self::KillAnalyzer => 0,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Outage { .. } => "outage",
            Self::Freeze { .. } => "freeze",
            Self::PacketLoss { .. } => "packet_loss",
            Self::Restart => "restart",
            Self::Kill => "kill",
            Self::KillAnalyzer => "kill_analyzer",
            Self::ResolutionChange { .. } => "resolution_change",
            Self::ClockStep { .. } => "clock_step",
        }
    }
}

/// `at_s` counts from the start of the measured period. Clock steps and kills hit
/// nvr and therefore have no camera; every other fault needs one.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Fault {
    pub at_s: u64,
    pub camera: Option<String>,
    #[serde(flatten)]
    pub kind: FaultKind,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    pub sut: Sut,
    pub warmup_s: u64,
    pub duration_s: u64,
    /// Time the recorder keeps running after the measured period, so that it
    /// can finish segments that started inside it.
    pub cooldown_s: u64,
    /// Limit for `nvr record`, which then deletes its oldest recordings.
    pub max_gb: Option<f64>,
    /// Runs `nvr analyze` beside `nvr record`.
    pub analyze: Option<Analyze>,
    #[serde(default)]
    pub fault: Vec<Fault>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Analyze {
    /// Pictures per second and camera.
    pub fps: f64,
    /// Finds out how many pictures the card can do: every chosen one goes
    /// through the model, with motion or without.
    #[serde(default)]
    pub capacity: bool,
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("invalid file {}", path.display()))
}

/// Names end up in file, container and host names, so keep them plain.
fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    ensure!(
        ok,
        "invalid name {name:?}: use lowercase letters, digits and '-'"
    );
    Ok(())
}

fn check_unique<'a>(what: &str, names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = BTreeSet::new();
    for name in names {
        check_name(name)?;
        ensure!(seen.insert(name), "duplicate {what} {name:?}");
    }
    Ok(())
}

impl Clips {
    pub fn load(path: &Path) -> Result<Self> {
        let clips: Self = load(path)?;
        clips.validate()?;
        Ok(clips)
    }

    fn validate(&self) -> Result<()> {
        check_unique("source", self.source.iter().map(|s| s.name.as_str()))?;
        check_unique("encoding", self.encoding.iter().map(|e| e.name.as_str()))?;
        for s in &self.source {
            let plain = !s.file.contains('/') && !s.file.starts_with(['.', '-']);
            ensure!(plain, "source {}: file must be a plain file name", s.name);
            let hex = s.sha256.len() == 64 && s.sha256.chars().all(|c| c.is_ascii_hexdigit());
            ensure!(hex, "source {}: sha256 must have 64 hex digits", s.name);
        }
        for e in &self.encoding {
            ensure!(
                self.source.iter().any(|s| s.name == e.source),
                "encoding {}: unknown source {:?}",
                e.name,
                e.source
            );
            ensure!(
                e.fps > 0 && e.gop > 0,
                "encoding {}: fps and gop must be positive",
                e.name
            );
        }
        Ok(())
    }

    pub fn encoding(&self, name: &str) -> Result<&Encoding> {
        self.encoding
            .iter()
            .find(|e| e.name == name)
            .with_context(|| format!("unknown encoding {name:?}"))
    }
}

pub fn load_cameras(path: &Path, clips: &Clips) -> Result<Vec<Camera>> {
    let file: CameraFile = load(path)?;
    check_unique("camera", file.camera.iter().map(|c| c.name.as_str()))?;
    for c in &file.camera {
        for name in [Some(&c.main), Some(&c.sub), c.alt.as_ref()]
            .into_iter()
            .flatten()
        {
            clips
                .encoding(name)
                .with_context(|| format!("camera {}", c.name))?;
        }
    }
    Ok(file.camera)
}

impl Scenario {
    pub fn load(path: &Path, cameras: &[Camera]) -> Result<Self> {
        let mut scenario: Self = load(path)?;
        scenario.validate(cameras)?;
        scenario.fault.sort_by_key(|f| f.at_s);
        Ok(scenario)
    }

    fn validate(&self, cameras: &[Camera]) -> Result<()> {
        check_name(&self.name)?;
        ensure!(self.duration_s > 0, "duration_s must be positive");
        ensure!(
            self.analyze.is_none() || self.sut == Sut::Nvr,
            "analyze works only with nvr"
        );
        let by_name: BTreeMap<_, _> = cameras.iter().map(|c| (c.name.as_str(), c)).collect();
        for f in &self.fault {
            let what = f.kind.label();
            let end = f.at_s.saturating_add(f.kind.duration_s());
            ensure!(
                end <= self.duration_s,
                "{what} at {} s ends after the test",
                f.at_s
            );
            match (&f.kind, &f.camera) {
                (FaultKind::ClockStep { offset_s, .. }, None) => {
                    ensure!(*offset_s != 0, "clock_step needs a non-zero offset_s");
                    ensure!(
                        self.sut != Sut::Frigate,
                        "clock_step does not work with Frigate"
                    );
                }
                (FaultKind::Kill, None) => {
                    ensure!(self.sut == Sut::Nvr, "kill needs the nvr recorder");
                }
                (FaultKind::KillAnalyzer, None) => {
                    ensure!(self.analyze.is_some(), "kill_analyzer needs analyze");
                }
                (
                    FaultKind::ClockStep { .. } | FaultKind::Kill | FaultKind::KillAnalyzer,
                    Some(_),
                ) => {
                    bail!("{what} affects the recorder, remove `camera`")
                }
                (_, None) => bail!("{what} at {} s needs a camera", f.at_s),
                (kind, Some(name)) => {
                    let camera = by_name
                        .get(name.as_str())
                        .with_context(|| format!("{what}: unknown camera {name:?}"))?;
                    if let FaultKind::ResolutionChange { .. } = kind {
                        ensure!(camera.alt.is_some(), "camera {name} has no `alt` encoding");
                    }
                    if let FaultKind::PacketLoss { percent, .. } = kind {
                        ensure!((1..=100).contains(percent), "percent must be 1 to 100");
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cameras() -> Vec<Camera> {
        let text = "[[camera]]\nname='cam01'\nmain='m'\nsub='s'\n";
        toml::from_str::<CameraFile>(text).unwrap().camera
    }

    fn scenario(fault: &str) -> Result<Scenario> {
        let head = "name='t'\nsut='reference'\nwarmup_s=1\nduration_s=100\ncooldown_s=1\n";
        let s: Scenario = toml::from_str(&format!("{head}[[fault]]\n{fault}"))?;
        s.validate(&cameras())?;
        Ok(s)
    }

    #[test]
    fn accepts_valid_faults() {
        let s = scenario("at_s=10\ncamera='cam01'\nkind='outage'\nduration_s=20").unwrap();
        assert_eq!(s.fault[0].kind, FaultKind::Outage { duration_s: 20 });
        scenario("at_s=10\nkind='clock_step'\nduration_s=20\noffset_s=3600").unwrap();
    }

    #[test]
    fn rejects_faults_that_cannot_work() {
        for (fault, message) in [
            (
                "at_s=90\ncamera='cam01'\nkind='outage'\nduration_s=20",
                "ends after",
            ),
            ("at_s=1\ncamera='nope'\nkind='restart'", "unknown camera"),
            ("at_s=1\nkind='restart'", "needs a camera"),
            ("at_s=1\nkind='kill_analyzer'", "needs analyze"),
            (
                "at_s=1\ncamera='cam01'\nkind='resolution_change'\nduration_s=5",
                "alt",
            ),
            (
                "at_s=1\ncamera='cam01'\nkind='packet_loss'\nduration_s=5\npercent=0",
                "percent",
            ),
            (
                "at_s=1\ncamera='cam01'\nkind='clock_step'\nduration_s=5\noffset_s=1",
                "remove",
            ),
        ] {
            let error = format!("{:#}", scenario(fault).unwrap_err());
            assert!(error.contains(message), "{fault}: {error}");
        }
    }

    #[test]
    fn names_cannot_escape_paths_or_commands() {
        for name in ["", "../x", "a b", "-rf/", "Cam", "a;b"] {
            assert!(check_name(name).is_err(), "{name}");
        }
        assert!(check_name("cam01-main").is_ok());
    }
}
