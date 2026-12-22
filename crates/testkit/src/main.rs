//! Test environment: simulated cameras, faults, measurements and reports.

mod collect;
mod config;
mod detection;
mod docker;
mod eval;
mod frames;
mod frigate;
mod gaps;
mod monitor;
mod prepare;
mod recordings;
mod report;
mod run;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::config::{Clips, Scenario};

#[derive(Parser)]
#[command(about, version)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Download and encode the clips played by the cameras.
    Prepare {
        #[arg(long, default_value = "/testbed")]
        config: PathBuf,
        #[arg(long)]
        data: PathBuf,
    },
    /// Run a scenario and write a report. Fails if the recording has
    /// problems that no injected fault explains.
    Run {
        #[arg(long, default_value = "/testbed")]
        config: PathBuf,
        /// Working directory; must have the same path on the Docker host.
        #[arg(long)]
        data: PathBuf,
        /// Name of a file in the `scenarios` directory, without `.toml`.
        #[arg(long, default_value = "full")]
        scenario: String,
        /// Directory below `data` for the results.
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "testbed:local")]
        image: String,
        #[arg(long, default_value = "nvr-analyze:local")]
        analyze_image: String,
        #[arg(
            long,
            default_value = "ghcr.io/blakeblackshear/frigate:stable-tensorrt"
        )]
        frigate_image: String,
        /// YOLO model for Frigate, as a path on the Docker host.
        #[arg(long)]
        frigate_model: Option<PathBuf>,
        #[arg(long, default_value_t = 100.0)]
        max_gb: f64,
        #[arg(long, default_value_t = 50.0)]
        min_free_gb: f64,
        #[arg(long)]
        keep_recordings: bool,
    },
    /// Compare detections with human annotations (COCO JSON).
    Eval {
        #[arg(long)]
        truth: PathBuf,
        #[arg(long)]
        detections: PathBuf,
        #[arg(long, default_value_t = 0.5)]
        min_score: f64,
    },
}

fn main() -> ExitCode {
    match execute(Cli::parse().command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}

fn execute(command: Cmd) -> Result<bool> {
    match command {
        Cmd::Prepare { config, data } => {
            prepare::prepare(
                &Clips::load(&config.join("clips.toml"))?,
                &data.join("clips"),
            )?;
            Ok(true)
        }
        Cmd::Run {
            config,
            data,
            scenario,
            name,
            image,
            analyze_image,
            frigate_image,
            frigate_model,
            max_gb,
            min_free_gb,
            keep_recordings,
        } => {
            let clips = Clips::load(&config.join("clips.toml"))?;
            let cameras = config::load_cameras(&config.join("cameras.toml"), &clips)?;
            let file = config.join("scenarios").join(format!("{scenario}.toml"));
            let scenario = Scenario::load(&file, &cameras)?;
            let clips_dir = data.join("clips");
            prepare::prepare(&clips, &clips_dir)?;
            run::run(&run::Options {
                clips,
                cameras,
                scenario,
                clips_dir,
                out: data.join("runs").join(name),
                image,
                analyze_image,
                frigate_image,
                frigate_model,
                max_gb,
                min_free_gb,
                keep_recordings,
            })
        }
        Cmd::Eval {
            truth,
            detections,
            min_score,
        } => {
            print!("{}", eval::run(&truth, &detections, min_score)?);
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The files in the repository have to load.
    #[test]
    fn shipped_configuration_is_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testbed");
        let clips = Clips::load(&dir.join("clips.toml")).unwrap();
        let cameras = config::load_cameras(&dir.join("cameras.toml"), &clips).unwrap();
        assert_eq!(cameras.len(), 16);
        for name in [
            "smoke",
            "clean",
            "full",
            "frigate",
            "nvr-smoke",
            "nvr-full",
            "nvr-day",
        ] {
            Scenario::load(&dir.join(format!("scenarios/{name}.toml")), &cameras).unwrap();
        }
    }
}
