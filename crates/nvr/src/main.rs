//! One program for all processes of the system.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use config::Config;
use tracing::error;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = config::APP_NAME, about, version)]
struct Cli {
    /// Configuration file.
    #[arg(
        long,
        short,
        global = true,
        default_value = "/etc/nvr/nvr.toml",
        env = "NVR_CONFIG"
    )]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Receive all cameras and record them.
    Record,
    /// Check the configuration file and exit.
    Check,
}

fn start_logging() {
    // Libraries stay silent: their messages may contain camera addresses.
    // What matters is reported by this program in its own words.
    let own = "off,nvr=info,record=info,api=info";
    let level = std::env::var("NVR_LOG").unwrap_or_else(|_| "info".into());
    let filter = match level.as_str() {
        "debug" | "warn" | "error" => own.replace("info", &level),
        _ => own.to_owned(),
    };
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    start_logging();
    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: Cli) -> Result<()> {
    let config = Config::load(&cli.config)?;
    match cli.command {
        Command::Record => tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?
            .block_on(record::run(config)),
        Command::Check => {
            println!(
                "the configuration is valid, {} cameras",
                config.cameras.len()
            );
            Ok(())
        }
    }
}
