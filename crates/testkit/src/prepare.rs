//! Downloads source clips and prepares the files the cameras play.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::config::{Clips, Codec, Encoding, Source};
use crate::frames::output;

/// Encoders running at the same time.
const JOBS: usize = 2;

pub fn prepare(clips: &Clips, dir: &Path) -> Result<()> {
    let sources = dir.join("source");
    std::fs::create_dir_all(&sources)?;
    let mut todo = Vec::new();
    for e in &clips.encoding {
        let source = clips
            .source
            .iter()
            .find(|s| s.name == e.source)
            .context("source missing")?;
        let args = ffmpeg_args(source, e);
        // Remember how a file was made, so that changed settings rebuild it.
        let recipe = format!(
            "{}\n-ss {} {}\n",
            source.sha256,
            source.start_s,
            args.join(" ")
        );
        let done = std::fs::read_to_string(dir.join(format!("{}.recipe", e.name)));
        if !dir.join(e.file()).exists() || done.ok().as_deref() != Some(&recipe) {
            todo.push((source, e, args, recipe));
        }
    }
    for s in &clips.source {
        if todo.iter().any(|(source, ..)| source.name == s.name) {
            download(&clips.base_url, s, &sources)?;
        }
    }
    for batch in todo.chunks(JOBS) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|(s, e, args, recipe)| scope.spawn(move || encode(dir, s, e, args, recipe)))
                .collect();
            jobs.into_iter()
                .try_for_each(|j| j.join().map_err(|_| anyhow::anyhow!("encoder panicked"))?)
        })?;
    }
    Ok(())
}

fn checksum(path: &Path) -> Result<String> {
    let text = output(Command::new("sha256sum").arg(path))?;
    Ok(text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned())
}

fn download(base_url: &str, source: &Source, dir: &Path) -> Result<()> {
    let path = dir.join(&source.file);
    if !path.exists() {
        println!("downloading {}", source.file);
        let part = dir.join(format!("{}.part", source.file));
        output(
            Command::new("curl")
                .args(["-sfL", "--retry", "3", "-o"])
                .arg(&part)
                .arg(format!("{base_url}/{}", source.file)),
        )?;
        std::fs::rename(&part, &path)?;
    }
    let actual = checksum(&path)?;
    ensure!(
        actual == source.sha256,
        "{}: checksum is {actual}",
        path.display()
    );
    Ok(())
}

fn ffmpeg_args(source: &Source, e: &Encoding) -> Vec<String> {
    let g = e.gop;
    let codec = match e.codec {
        Codec::H264 => {
            format!("-c:v libx264 -preset veryfast -bf 0 -g {g} -keyint_min {g} -sc_threshold 0")
        }
        Codec::H265 => format!(
            "-c:v libx265 -preset ultrafast -tag:v hvc1 -x265-params \
             keyint={g}:min-keyint={g}:scenecut=0:bframes=0:open-gop=0:log-level=error"
        ),
    };
    let rate = e.bitrate_k;
    format!(
        "-t {} -an -vf fps={},scale={}:{},setsar=1,format=yuv420p {codec} \
         -b:v {rate}k -maxrate {rate}k -bufsize {}k -movflags +faststart",
        source.duration_s,
        e.fps,
        e.width,
        e.height,
        rate * 2
    )
    .split_whitespace()
    .map(str::to_owned)
    .collect()
}

fn encode(dir: &Path, source: &Source, e: &Encoding, args: &[String], recipe: &str) -> Result<()> {
    let input = dir.join("source").join(&source.file);
    println!("encoding {}", e.name);
    let part = dir.join(format!("{}.part.mp4", e.name));
    output(
        Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
            .args(["-ss", &source.start_s.to_string(), "-i"])
            .arg(input)
            .args(args)
            .arg(&part),
    )?;
    std::fs::rename(&part, dir.join(e.file()))?;
    std::fs::write(dir.join(format!("{}.recipe", e.name)), recipe)?;
    Ok(())
}
