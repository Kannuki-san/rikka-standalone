use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::{fs, io};

use rikka_nt_processor::{Numbering, PROCESSOR_LIMIT};
use rustix::process::Pid;
use rustix::thread::{CpuSet, sched_getaffinity, sched_setaffinity};

const CPUS: &str = "/sys/devices/system/cpu";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CacheKind {
    Unified = 0,
    Instruction = 1,
    Data = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Cache {
    pub(crate) level: u8,
    pub(crate) kind: CacheKind,
    pub(crate) processors: u64,
    pub(crate) size: u32,
    pub(crate) line_size: u16,
    pub(crate) associativity: u8,
}

#[derive(Debug)]
pub(crate) struct Topology {
    numbering: Numbering,
    has_numbers_of_host: bool,
    leaves_some_out: bool,
    pub(crate) cores: BTreeSet<u64>,
    pub(crate) packages: BTreeSet<u64>,
    pub(crate) caches: BTreeSet<Cache>,
    fast: u64,
}

fn read(folder: &Path, name: &str) -> Option<String> {
    fs::read_to_string(folder.join(name))
        .ok()
        .map(|text| text.trim().to_owned())
}

fn listed(list: &str) -> impl Iterator<Item = u32> {
    list.split(',').flat_map(|part| {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        match (first.parse::<u32>(), last.parse::<u32>()) {
            (Ok(first), Ok(last)) => first..last + 1,
            _ => 0..0,
        }
    })
}

fn folder_of(host: u32) -> PathBuf {
    Path::new(CPUS).join(format!("cpu{host}"))
}

fn node_of(host: u32) -> u32 {
    let entries = fs::read_dir(folder_of(host))
        .into_iter()
        .flatten()
        .flatten();
    let mut nodes = entries.filter_map(|entry| {
        let name = entry.file_name();
        name.to_str()?.strip_prefix("node")?.parse().ok()
    });
    nodes.next().unwrap_or_default()
}

fn usable() -> Vec<u32> {
    let allowed = sched_getaffinity(None).ok();
    let is_allowed = |host: &u32| {
        let host = *host as usize;
        allowed
            .as_ref()
            .is_none_or(|allowed| host >= CpuSet::MAX_CPU || allowed.is_set(host))
    };
    let online = read(Path::new(CPUS), "online").unwrap_or_else(|| "0".to_owned());
    listed(&online).filter(is_allowed).collect()
}

fn size(text: &str) -> Option<u32> {
    match text.strip_suffix('K') {
        Some(kilobytes) => kilobytes.parse::<u32>().ok().map(|size| size * 1024),
        None => text.parse().ok(),
    }
}

fn cache(folder: &Path, numbering: &Numbering) -> Option<Cache> {
    Some(Cache {
        level: read(folder, "level")?.parse().ok()?,
        kind: match read(folder, "type")?.as_str() {
            "Instruction" => CacheKind::Instruction,
            "Data" => CacheKind::Data,
            _ => CacheKind::Unified,
        },
        processors: numbering.mask(listed(&read(folder, "shared_cpu_list")?)),
        size: size(&read(folder, "size")?)?,
        line_size: read(folder, "coherency_line_size")?.parse().ok()?,
        associativity: read(folder, "ways_of_associativity")?.parse().ok()?,
    })
}

fn fast(numbering: &Numbering) -> u64 {
    if let Some(cores) = read(Path::new("/sys/devices/cpu_core"), "cpus") {
        let fast = numbering.mask(listed(&cores));
        return if fast == numbering.all() { 0 } else { fast };
    }
    let capacities = numbering.hosts().iter().filter_map(|&host| {
        let capacity = read(&folder_of(host), "cpu_capacity")?;
        Some((host, capacity.parse::<u32>().ok()?))
    });
    let capacities = capacities.collect::<Vec<_>>();
    let least = capacities.iter().map(|(_, capacity)| *capacity).min();
    let faster = capacities
        .iter()
        .filter(|(_, capacity)| Some(*capacity) > least);
    numbering.mask(faster.map(|(host, _)| *host))
}

impl Topology {
    pub(crate) fn current() -> &'static Self {
        static CURRENT: OnceLock<Topology> = OnceLock::new();
        CURRENT.get_or_init(Self::detect)
    }

    fn detect() -> Self {
        let usable = usable();
        let numbering = Numbering::new(usable.iter().copied());
        let hosts = numbering.hosts();
        let mut topology = Self {
            has_numbers_of_host: numbering.is_of_host()
                && hosts.iter().all(|host| node_of(*host) == 0),
            leaves_some_out: usable.len() > hosts.len(),
            fast: fast(&numbering),
            cores: BTreeSet::new(),
            packages: BTreeSet::new(),
            caches: BTreeSet::new(),
            numbering,
        };
        for &host in topology.numbering.hosts() {
            let folder = folder_of(host);
            let shared = |name: &str| {
                let list = read(&folder.join("topology"), name);
                let list = list.unwrap_or_else(|| host.to_string());
                topology.numbering.mask(listed(&list))
            };
            topology.cores.insert(shared("core_cpus_list"));
            topology.packages.insert(shared("package_cpus_list"));
            for index in 0.. {
                let folder = folder.join(format!("cache/index{index}"));
                if !folder.exists() {
                    break;
                }
                topology.caches.extend(cache(&folder, &topology.numbering));
            }
        }
        topology
    }

    pub(crate) fn has_numbers_of_host(&self) -> bool {
        self.has_numbers_of_host
    }

    pub(crate) fn keep_to_numbered(&self) -> io::Result<()> {
        if !self.leaves_some_out {
            return Ok(());
        }
        tracing::warn!("programs use only the first {PROCESSOR_LIMIT} processors");
        self.place(None, self.processors())
    }

    pub(crate) fn place(&self, thread: Option<Pid>, processors: u64) -> io::Result<()> {
        let mut hosts = CpuSet::new();
        for host in self.numbering.hosts_in(processors) {
            if (host as usize) < CpuSet::MAX_CPU {
                hosts.set(host as usize);
            }
        }
        Ok(sched_setaffinity(thread, &hosts)?)
    }

    pub(crate) fn processor_in_use(&self) -> u32 {
        let host = unsafe { libc::sched_getcpu() }.max(0) as u32;
        self.number(host).unwrap_or_default()
    }

    pub(crate) fn number(&self, host: u32) -> Option<u32> {
        self.numbering.number(host)
    }

    pub(crate) fn processors(&self) -> u64 {
        self.numbering.all()
    }

    pub(crate) fn hosts(&self) -> &[u32] {
        self.numbering.hosts()
    }

    pub(crate) fn efficiency(&self, mask: u64) -> u8 {
        u8::from(self.fast & mask != 0)
    }

    pub(crate) fn processor_count(&self) -> u32 {
        self.numbering.count()
    }
}
