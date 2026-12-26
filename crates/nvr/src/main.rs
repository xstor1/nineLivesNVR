//! One program for all processes of the system.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use config::Watch;
use tracing::error;
use tracing_subscriber::EnvFilter;

/// It gives a sign of life every second, but a slow disk can hold it up.
const RECORDER_SILENT_MS: i64 = 10_000;

#[derive(Parser)]
#[command(name = config::APP_NAME, about)]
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
        /// Configuration of go2rtc, kept up to date when cameras change. It also has
        /// the password for it, so the live view needs it.
        #[arg(long, env = "NVR_GO2RTC")]
        go2rtc: Option<PathBuf>,
        /// Directory in which update/helper.sh tells about new versions.
        #[arg(long, env = "NVR_UPDATE")]
        update: Option<PathBuf>,
    },
    /// Check the configuration file and exit.
    Check,
    /// Tell how many cameras are being recorded. Fails if the recorder does not run.
    Status {
        /// Only a sign of life after this time counts, in seconds since 1970.
        #[arg(long)]
        since: Option<i64>,
    },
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
    let own = "off,nvr=info,receive=info,record=info,analyze=info,api=info,\
               config=info,notify=info,index=info,events=info,media=info";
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

fn runtime(threads: usize) -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build()
}

fn block_on(threads: usize, future: impl Future<Output = Result<()>>) -> Result<()> {
    runtime(threads)?.block_on(future)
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
    if let Command::Record = cli.command {
        // A slip in a file must not cost recordings.
        let (config, watch, problems) = Watch::start_anyway(&cli.config)?;
        let runtime = runtime(2)?;
        let result = runtime.block_on(record::run(config, watch, problems));
        // Threads that wait for a broken disk must not hold up the next start.
        runtime.shutdown_background();
        return result;
    }
    let (config, watch) = Watch::start(&cli.config)?;
    match cli.command {
        Command::Analyze { every_picture } => {
            block_on(2, analyze::run(config, watch, every_picture))
        }
        Command::Api {
            web,
            go2rtc,
            update,
        } => {
            let place = api::Place {
                config: cli.config,
                go2rtc,
                update,
            };
            block_on(2, api::run(config, watch, place, web))
        }
        Command::Check => {
            println!(
                "the configuration is valid, {} cameras",
                config.cameras.len()
            );
            Ok(())
        }
        Command::Status { since } => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
            let since_ms = match since {
                Some(seconds) => seconds.saturating_mul(1000),
                None => i64::try_from(now.as_millis())? - RECORDER_SILENT_MS,
            };
            let (recorded, all) = record::recording(&config, since_ms)?;
            // The number comes first for install.sh.
            println!("{recorded} of {all} cameras are being recorded");
            Ok(())
        }
        Command::Go2rtcConfig { output } => {
            let key = api::go2rtc_key(&output)?;
            let text = api::go2rtc_config(&config.api, &config.cameras, &key);
            config::write_private(&output, &text)
                .with_context(|| format!("cannot write {}", output.display()))
        }
        Command::Record | Command::HashPassword => Ok(()),
    }
}
