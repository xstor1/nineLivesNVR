//! Reads per-frame hashes of the compressed picture data.
//!
//! Only the coded slices are hashed. Parameter sets and other metadata may
//! legitimately move around between the camera and the recording.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::config::Codec;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Packet {
    pub pts_s: f64,
    pub hash: u128,
}

/// A prepared file: what a camera sends, in order, before it loops.
#[derive(Debug, Clone)]
pub struct SourceClip {
    pub hashes: Vec<u128>,
    pub keyframes: Vec<bool>,
}

pub fn output(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command
        .output()
        .with_context(|| format!("cannot start {name}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    ensure!(
        out.status.success(),
        "{name} failed ({}): {}",
        out.status,
        stderr.trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn packets(path: &Path, codec: Codec) -> Result<Vec<Packet>> {
    let filter = match codec {
        Codec::H264 => "h264_mp4toannexb,filter_units=pass_types=1-5",
        Codec::H265 => "hevc_mp4toannexb,filter_units=pass_types=0-31",
    };
    let text = output(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-copyts",
                "-i",
            ])
            .arg(path)
            .args(["-map", "0:v:0", "-c", "copy", "-copyinkf", "-bsf:v", filter])
            .args(["-f", "framemd5", "-"]),
    )?;
    parse_framemd5(&text).with_context(|| format!("frame hashes of {}", path.display()))
}

fn parse_framemd5(text: &str) -> Result<Vec<Packet>> {
    let mut time_base = None;
    let mut packets = Vec::new();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("#tb 0:") {
            let (num, den) = value.trim().split_once('/').context("bad time base")?;
            time_base = Some(num.parse::<f64>()? / den.parse::<f64>()?);
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split(',').map(str::trim).collect();
        ensure!(fields.len() >= 6, "unexpected line {line:?}");
        let pts: f64 = fields[2]
            .parse()
            .with_context(|| format!("bad pts in {line:?}"))?;
        packets.push(Packet {
            pts_s: pts * time_base.context("time base missing")?,
            hash: u128::from_str_radix(fields[5], 16)?,
        });
    }
    Ok(packets)
}

impl SourceClip {
    pub fn read(path: &Path, codec: Codec) -> Result<Self> {
        let hashes: Vec<_> = packets(path, codec)?.iter().map(|p| p.hash).collect();
        let flags = output(
            Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "packet=flags",
                ])
                .args(["-of", "csv=p=0"])
                .arg(path),
        )?;
        let keyframes: Vec<_> = flags
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.starts_with('K'))
            .collect();
        ensure!(
            hashes.len() == keyframes.len() && keyframes.first() == Some(&true),
            "{}: {} frames, {} flags; the first frame must be a keyframe",
            path.display(),
            hashes.len(),
            keyframes.len()
        );
        Ok(Self { hashes, keyframes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_framemd5_output() {
        let text = "#format: frame checksums\n#tb 0: 1/90000\n#dimensions 0: 0x0\n\
            0,      90000,      90000,     6000,     1234, 000000000000000000000000000000ff\n\
            0,      96000,      96000,     6000,       12, 00000000000000000000000000000001\n";
        let p = parse_framemd5(text).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(
            p[0],
            Packet {
                pts_s: 1.0,
                hash: 255
            }
        );
        assert!((p[1].pts_s - 96000.0 / 90000.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_truncated_output() {
        assert!(parse_framemd5("#tb 0: 1/90000\n0, 1, 1\n").is_err());
        assert!(parse_framemd5("0, 1, 1, 1, 1, ff\n").is_err());
    }
}
