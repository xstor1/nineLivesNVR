//! One program for all processes of the system.

use std::fs::File;
use std::io::{IsTerminal, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, ensure};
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
    /// Find objects in the substreams and store events. Needs an NVIDIA card.
    Analyze {
        /// Look at every chosen picture, even without motion, to measure speed.
        #[arg(long)]
        every_picture: bool,
    },
    /// Serve the web interface.
    Api {
        /// Directory with the web pages.
        #[arg(long, default_value = "/usr/share/nvr/web", env = "NVR_WEB")]
        web: PathBuf,
    },
    /// Check the configuration file and exit.
    Check,
    /// Read a password from standard input and print its hash.
    HashPassword,
    /// Write the configuration of go2rtc. It contains camera passwords.
    Go2rtcConfig {
        /// File to write, readable only by its owner.
        output: PathBuf,
    },
}

fn start_logging() {
    // Libraries stay silent: their messages may contain camera addresses.
    // What matters is reported by this program in its own words.
    let own = "off,nvr=info,receive=info,record=info,analyze=info,api=info";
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

fn block_on(threads: usize, future: impl Future<Output = Result<()>>) -> Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()?
        .block_on(future)
}

fn execute(cli: Cli) -> Result<()> {
    if let Command::HashPassword = cli.command {
        let mut password = String::new();
        std::io::stdin().read_line(&mut password)?;
        let password = password.trim_end_matches(['\r', '\n']);
        ensure!(password.len() >= 8, "use at least 8 characters");
        println!("{}", api::hash_password(password)?);
        return Ok(());
    }
    let config = Config::load(&cli.config)?;
    match cli.command {
        Command::Record => block_on(2, record::run(config)),
        Command::Analyze { every_picture } => block_on(2, analyze::run(config, every_picture)),
        Command::Api { web } => block_on(2, api::run(config, web)),
        Command::Check => {
            println!(
                "the configuration is valid, {} cameras",
                config.cameras.len()
            );
            Ok(())
        }
        Command::Go2rtcConfig { output } => write_private(&output, &api::go2rtc_config(&config)),
        Command::HashPassword => Ok(()),
    }
}

/// Replaces a file in one step without ever making its content public.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .with_context(|| format!("cannot write {}", new.display()))?;
    file.write_all(text.as_bytes())?;
    std::fs::rename(&new, path).with_context(|| format!("cannot write {}", path.display()))
}
