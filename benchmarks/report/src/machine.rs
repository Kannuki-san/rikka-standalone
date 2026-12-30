use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

const PROCESSORS: &str = "/sys/devices/system/cpu";
const GIB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub processor: String,
    pub cores: usize,
    pub threads: usize,
    pub governor: Option<String>,
    pub memory_gib: u64,
    pub graphics: Vec<String>,
    pub kernel: String,
}

impl Machine {
    pub(crate) fn here() -> Result<Self> {
        Ok(Self {
            processor: field("/proc/cpuinfo", "model name")?,
            cores: physical_cores()?,
            threads: std::thread::available_parallelism()
                .map_err(Error::file(PROCESSORS))?
                .get(),
            governor: std::fs::read_to_string(format!(
                "{PROCESSORS}/cpu0/cpufreq/scaling_governor"
            ))
            .ok()
            .map(|governor| governor.trim().to_owned()),
            memory_gib: memory()?,
            graphics: rikka_sysmon::gpu::Gpu::new()
                .adapters()
                .into_iter()
                .map(|adapter| format!("{} ({})", adapter.name, adapter.driver))
                .collect(),
            kernel: kernel()?,
        })
    }
}

pub(crate) fn kernel() -> Result<String> {
    Ok(format!(
        "Linux {}",
        read("/proc/sys/kernel/osrelease")?.trim()
    ))
}

pub(crate) fn physical_cores() -> Result<usize> {
    let folder = Path::new(PROCESSORS);
    let mut cores = BTreeSet::new();
    for entry in std::fs::read_dir(folder).map_err(Error::file(folder))? {
        let siblings = entry
            .map_err(Error::file(folder))?
            .path()
            .join("topology/thread_siblings_list");
        if let Ok(threads) = std::fs::read_to_string(siblings) {
            cores.insert(threads);
        }
    }
    Ok(cores.len().max(1))
}

fn memory() -> Result<u64> {
    let kibibytes = field("/proc/meminfo", "MemTotal")?;
    let kibibytes: f64 = kibibytes
        .trim_end_matches(" kB")
        .parse()
        .unwrap_or_default();
    Ok((kibibytes / GIB).round() as u64)
}

fn field(path: &str, name: &str) -> Result<String> {
    Ok(read(path)?
        .lines()
        .find_map(|line| line.strip_prefix(name)?.split_once(':'))
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default())
}

fn read(path: &str) -> Result<String> {
    std::fs::read_to_string(path).map_err(Error::file(path))
}
