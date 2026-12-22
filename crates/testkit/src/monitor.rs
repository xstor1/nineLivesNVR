//! Samples CPU, memory and GPU use of the system under test and the host.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use nvml_wrapper::Nvml;
use nvml_wrapper::enums::device::UsedGpuMemory;

const MB: f64 = 1024.0 * 1024.0;

pub type Series = BTreeMap<(String, String), Vec<f64>>;

struct Group {
    name: &'static str,
    ids: Vec<String>,
}

pub struct Monitor {
    nvml: Option<Nvml>,
    groups: Vec<Group>,
    csv: fs::File,
    start: Instant,
    last_cpu: BTreeMap<String, (Instant, f64)>,
    last_host: Option<(f64, f64)>,
    pub series: Series,
}

/// CPU time in seconds and private memory in bytes from cgroup v2 files.
fn parse_cgroup(cpu_stat: &str, memory_stat: &str) -> Option<(f64, f64)> {
    let field = |text: &str, key: &str| -> Option<f64> {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.trim().parse().ok())
    };
    Some((
        field(cpu_stat, "usage_usec ")? / 1e6,
        field(memory_stat, "anon ")?,
    ))
}

/// Busy and total CPU time from the first line of `/proc/stat`.
fn parse_host_cpu(stat: &str) -> Option<(f64, f64)> {
    let values: Vec<f64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .flat_map(str::parse)
        .collect();
    let total: f64 = values.iter().sum();
    Some((total - values.get(3)? - values.get(4)?, total))
}

fn cgroup_dir(id: &str) -> Option<PathBuf> {
    [
        format!("system.slice/docker-{id}.scope"),
        format!("docker/{id}"),
    ]
    .iter()
    .map(|p| PathBuf::from("/sys/fs/cgroup").join(p))
    .find(|p| p.exists())
}

impl Monitor {
    pub fn new(csv: &std::path::Path, start: Instant) -> Result<Self> {
        let nvml = Nvml::builder()
            .lib_path("libnvidia-ml.so.1".as_ref())
            .init();
        if let Err(e) = &nvml {
            println!("GPU will not be measured: {e}");
        }
        let mut csv = fs::File::create(csv).with_context(|| format!("{}", csv.display()))?;
        writeln!(csv, "time_s,source,metric,value")?;
        Ok(Self {
            nvml: nvml.ok(),
            groups: Vec::new(),
            csv,
            start,
            last_cpu: BTreeMap::new(),
            last_host: None,
            series: Series::new(),
        })
    }

    pub fn gpu_name(&self) -> Option<String> {
        let nvml = self.nvml.as_ref()?;
        let name = nvml.device_by_index(0).ok()?.name().ok()?;
        Some(format!(
            "{name}, driver {}",
            nvml.sys_driver_version().ok()?
        ))
    }

    pub fn watch(&mut self, name: &'static str, ids: Vec<String>) {
        self.groups.push(Group { name, ids });
    }

    pub fn record(&mut self, source: &str, metric: &str, value: f64) -> Result<()> {
        let time = self.start.elapsed().as_secs_f64();
        writeln!(self.csv, "{time:.1},{source},{metric},{value:.2}")?;
        self.series
            .entry((source.into(), metric.into()))
            .or_default()
            .push(value);
        Ok(())
    }

    /// Readings that fail are left out rather than reported as zero: containers
    /// come and go while faults are injected.
    pub fn sample(&mut self) -> Result<()> {
        let mut values: Vec<(&str, &str, f64)> = Vec::new();
        if let Some((busy, total)) = fs::read_to_string("/proc/stat")
            .ok()
            .as_deref()
            .and_then(parse_host_cpu)
            && let Some((b, t)) = self.last_host.replace((busy, total))
            && total > t
        {
            values.push(("host", "cpu_percent", (busy - b) / (total - t) * 100.0));
        }

        let mut pids: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
        for group in &self.groups {
            let (mut cpu, mut memory, mut complete) = (0.0, 0.0, !group.ids.is_empty());
            for id in &group.ids {
                let read = cgroup_dir(id).and_then(|dir| {
                    let text = |f: &str| fs::read_to_string(dir.join(f)).ok();
                    if let Some(list) = text("cgroup.procs") {
                        let list = list.lines().filter_map(|l| l.parse::<u32>().ok());
                        pids.entry(group.name).or_default().extend(list);
                    }
                    parse_cgroup(&text("cpu.stat")?, &text("memory.stat")?)
                });
                let Some((seconds, anon)) = read else {
                    complete = false;
                    continue;
                };
                memory += anon;
                let now = Instant::now();
                match self.last_cpu.insert(id.clone(), (now, seconds)) {
                    Some((then, before)) if seconds >= before => {
                        cpu += (seconds - before) / (now - then).as_secs_f64() * 100.0;
                    }
                    _ => complete = false,
                }
            }
            if complete {
                values.push((group.name, "cpu_percent_of_one_thread", cpu));
                values.push((group.name, "ram_private_mb", memory / MB));
            }
        }

        if let Some(device) = self.nvml.as_ref().and_then(|n| n.device_by_index(0).ok()) {
            if let Ok(memory) = device.memory_info() {
                values.push(("gpu", "vram_total_used_mb", memory.used as f64 / MB));
            }
            if let Ok(use_) = device.utilization_rates() {
                values.push(("gpu", "gpu_percent", f64::from(use_.gpu)));
            }
            if let Ok(decoder) = device.decoder_utilization() {
                values.push(("gpu", "nvdec_percent", f64::from(decoder.utilization)));
            }
            let processes = device.running_compute_processes();
            for name in ["recorder", "analyzer"] {
                let (Ok(processes), Some(own)) = (&processes, pids.get(name)) else {
                    continue;
                };
                let used = processes.iter().filter(|p| own.contains(&p.pid));
                let used = used.map(|p| match p.used_gpu_memory {
                    UsedGpuMemory::Used(bytes) => bytes as f64 / MB,
                    UsedGpuMemory::Unavailable => 0.0,
                });
                // Adding zero turns the -0.0 of an empty sum into 0.0.
                values.push((name, "vram_mb", used.sum::<f64>() + 0.0));
            }
        }
        for (source, metric, value) in values {
            self.record(source, metric, value)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cgroup_files() {
        let cpu = "usage_usec 2500000\nuser_usec 1\n";
        let memory = "anon 1048576\nfile 99\nanon_thp 5\n";
        assert_eq!(parse_cgroup(cpu, memory), Some((2.5, 1048576.0)));
        assert_eq!(parse_cgroup("", memory), None);
    }

    #[test]
    fn idle_and_iowait_are_not_busy() {
        assert_eq!(
            parse_host_cpu("cpu  10 0 10 70 10 0 0 0 0 0\n"),
            Some((20.0, 100.0))
        );
    }
}
