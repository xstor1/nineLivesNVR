//! Thin wrapper around the Docker CLI.
//!
//! The test machine may run other services. Everything created here has a fixed
//! name prefix and label, and nothing without them is ever changed.

use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::frames::output;

const PREFIX: &str = "testbed-";
const LABEL: &str = "org.testbed.managed=1";
pub const NETWORK: &str = "testbed";

/// Name of a container managed by this tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container(String);

impl Container {
    pub fn new(name: &str) -> Self {
        Self(format!("{PREFIX}{name}"))
    }

    fn checked(&self) -> Result<&str> {
        let filter = format!("name=^/{}$", self.0);
        let label = format!("label={LABEL}");
        let found = docker(&["ps", "-aq", "--filter", &filter, "--filter", &label])?;
        ensure!(
            !found.trim().is_empty(),
            "container {} is not managed by the test tool",
            self.0
        );
        Ok(&self.0)
    }

    pub fn id(&self) -> Result<String> {
        Ok(docker(&["inspect", "-f", "{{.Id}}", self.checked()?])?
            .trim()
            .to_owned())
    }

    pub fn running(&self) -> Result<bool> {
        Ok(docker(&["inspect", "-f", "{{.State.Running}}", self.checked()?])?.trim() == "true")
    }

    pub fn action(&self, args: &[&str]) -> Result<()> {
        let name = self.checked()?;
        docker(&[args, &[name]].concat()).map(drop)
    }

    pub fn exec(&self, args: &[&str]) -> Result<String> {
        let name = self.checked()?;
        docker(&[&["exec", name], args].concat())
    }

    /// Everything the container printed, both streams.
    pub fn logs(&self) -> Result<String> {
        let out = Command::new("docker")
            .args(["logs", self.checked()?])
            .output()?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        Ok(text(&out.stdout) + &text(&out.stderr))
    }

    /// Starts a container. `options` go before the image, `args` after it.
    pub fn start(&self, options: &[String], image: &str, args: &[String]) -> Result<()> {
        // Low CPU weight: whatever else runs on the machine goes first.
        let mut command = Command::new("docker");
        command
            .args([
                "run",
                "-d",
                "--init",
                "--cpu-shares",
                "128",
                "--label",
                LABEL,
            ])
            .args(["--network", NETWORK, "--name", &self.0])
            .args(options)
            .arg(image)
            .args(args);
        output(&mut command)
            .with_context(|| format!("starting {}", self.0))
            .map(drop)
    }
}

pub fn docker(args: &[&str]) -> Result<String> {
    output(Command::new("docker").args(args))
}

pub fn remove_all() -> Result<()> {
    let ids = docker(&["ps", "-aq", "--filter", &format!("label={LABEL}")])?;
    let ids: Vec<_> = ids.split_whitespace().collect();
    if !ids.is_empty() {
        docker(&[&["rm", "-f"], ids.as_slice()].concat())?;
    }
    Ok(())
}

/// Creates the network without a route to the outside.
pub fn ensure_network() -> Result<()> {
    if docker(&["network", "inspect", NETWORK]).is_err() {
        docker(&["network", "create", "--internal", "--label", LABEL, NETWORK])?;
    }
    Ok(())
}
