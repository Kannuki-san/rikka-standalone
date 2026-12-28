use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const CPUS: &str = "/sys/devices/system/cpu";
const GROUP_LIMIT: usize = 64;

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

#[derive(Debug, Default)]
pub(crate) struct Topology {
    pub(crate) processors: u64,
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

fn mask(list: &str) -> u64 {
    let mut mask = 0;
    for part in list.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        if let (Ok(first), Ok(last)) = (first.parse::<usize>(), last.parse::<usize>()) {
            for processor in first..=last.min(GROUP_LIMIT - 1) {
                mask |= 1 << processor;
            }
        }
    }
    mask
}

fn size(text: &str) -> Option<u32> {
    match text.strip_suffix('K') {
        Some(kilobytes) => kilobytes.parse::<u32>().ok().map(|size| size * 1024),
        None => text.parse().ok(),
    }
}

fn cache(folder: &Path) -> Option<Cache> {
    Some(Cache {
        level: read(folder, "level")?.parse().ok()?,
        kind: match read(folder, "type")?.as_str() {
            "Instruction" => CacheKind::Instruction,
            "Data" => CacheKind::Data,
            _ => CacheKind::Unified,
        },
        processors: mask(&read(folder, "shared_cpu_list")?),
        size: size(&read(folder, "size")?)?,
        line_size: read(folder, "coherency_line_size")?.parse().ok()?,
        associativity: read(folder, "ways_of_associativity")?.parse().ok()?,
    })
}

fn fast(online: u64) -> u64 {
    if let Some(cores) = read(Path::new("/sys/devices/cpu_core"), "cpus") {
        let fast = mask(&cores) & online;
        return if fast == online { 0 } else { fast };
    }
    let capacities = (0..GROUP_LIMIT)
        .filter(|index| online & 1 << index != 0)
        .filter_map(|index| {
            let folder = Path::new(CPUS).join(format!("cpu{index}"));
            Some((index, read(&folder, "cpu_capacity")?.parse::<u32>().ok()?))
        })
        .collect::<Vec<_>>();
    let least = capacities.iter().map(|(_, capacity)| *capacity).min();
    capacities
        .iter()
        .filter(|(_, capacity)| Some(*capacity) > least)
        .fold(0, |fast, (index, _)| fast | 1 << index)
}

impl Topology {
    pub(crate) fn current() -> &'static Self {
        static CURRENT: OnceLock<Topology> = OnceLock::new();
        CURRENT.get_or_init(Self::detect)
    }

    fn detect() -> Self {
        let cpus = Path::new(CPUS);
        let online = read(cpus, "online").map_or(1, |list| mask(&list));
        let mut topology = Self {
            processors: online,
            fast: fast(online),
            ..Self::default()
        };
        for processor in (0..GROUP_LIMIT).filter(|index| online & 1 << index != 0) {
            let folder = cpus.join(format!("cpu{processor}"));
            let shared = |name: &str| {
                read(&folder.join("topology"), name).map_or(1 << processor, |list| mask(&list))
            };
            topology.cores.insert(shared("core_cpus_list"));
            topology.packages.insert(shared("package_cpus_list"));
            for index in 0.. {
                let folder = folder.join(format!("cache/index{index}"));
                if !folder.exists() {
                    break;
                }
                topology.caches.extend(cache(&folder));
            }
        }
        topology
    }

    pub(crate) fn efficiency(&self, mask: u64) -> u8 {
        u8::from(self.fast & mask != 0)
    }

    pub(crate) fn processor_count(&self) -> u32 {
        self.processors.count_ones()
    }
}
