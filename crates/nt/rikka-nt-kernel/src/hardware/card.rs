use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rikka_nt_shared::Private;

use crate::pci::{model_of, vendor};
use crate::preferences::preferences;

/// A graphics card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub vendor: u16,
    pub device: u16,
    pub subsystem_vendor: u16,
    pub subsystem: u16,
    pub revision: u8,
    /// Bus, device and function.
    pub place: [u8; 3],
    pub memory: u64,
    /// The version its driver for Windows would have.
    pub driver_version: [u16; 4],
}

fn number(folder: &Path, name: &str) -> Option<u64> {
    let text = fs::read_to_string(folder.join(name)).ok()?;
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => text.parse().ok(),
    }
}

fn name_of(slot: &str, vendor: u16) -> Option<String> {
    let maker = match vendor {
        vendor::AMD => "AMD ",
        vendor::NVIDIA => "NVIDIA ",
        vendor::INTEL => "Intel(R) ",
        _ => "",
    };
    let name = model_of(slot)?;
    let sold_as = name
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .map_or(name.as_str(), |(inside, _)| inside);
    Some(format!("{maker}{sold_as}"))
}

fn largest_range(folder: &Path) -> Option<u64> {
    let ranges = fs::read_to_string(folder.join("resource")).ok()?;
    let len = |line: &str| {
        let mut ends = line
            .split_whitespace()
            .map_while(|end| u64::from_str_radix(end.trim_start_matches("0x"), 16).ok());
        let (start, end) = (ends.next()?, ends.next()?);
        (end > start).then(|| end - start + 1)
    };
    ranges.lines().filter_map(len).max()
}

fn memory_of(slot: &str, folder: &Path, vendor: u16) -> u64 {
    let of_nvidia = || {
        let _private = Private::enter();
        let library = rikka_nvml::load()
            .inspect_err(|error| tracing::warn!(%error, "failed to ask for memory of the card"))
            .ok()?;
        let card = library.device_by_pci_bus_id(slot).ok()?;
        card.memory_info().ok().map(|memory| memory.total)
    };
    let of_intel = || {
        let nodes = fs::read_dir(folder.join("drm")).ok()?;
        let mut nodes = nodes.flatten().map(|node| node.path());
        nodes.find_map(|node| number(&node, "lmem_total_bytes"))
    };
    let told = match vendor {
        vendor::AMD => number(folder, "mem_info_vram_total"),
        vendor::NVIDIA => of_nvidia(),
        vendor::INTEL => of_intel(),
        _ => None,
    };
    told.or_else(|| largest_range(folder)).unwrap_or_default()
}

fn driver_version(vendor: u16) -> [u16; 4] {
    const NVIDIA_BRANCH: u32 = 1;
    match vendor {
        vendor::NVIDIA => {
            let text = fs::read_to_string("/sys/module/nvidia/version").unwrap_or_default();
            let mut parts = text.trim().split('.').map_while(|part| part.parse().ok());
            let (major, minor): (u32, u32) =
                (parts.next().unwrap_or(600), parts.next().unwrap_or(0));
            let digits = major * 100 + minor;
            let third = NVIDIA_BRANCH * 10 + digits / 10_000 % 10;
            [32, 0, third as u16, (digits % 10_000) as u16]
        }
        vendor::AMD => [32, 0, 21025, 1024],
        vendor::INTEL => [32, 0, 101, 8136],
        _ => [32, 0, 15, 0],
    }
}

impl Card {
    fn at(folder: &Path) -> Option<Self> {
        let slot = folder.file_name()?.to_str()?;
        let half = |name: &str| number(folder, name).map(|number| number as u16);
        let vendor = half("vendor")?;
        let mut parts = slot
            .rsplit([':', '.'])
            .map_while(|part| u8::from_str_radix(part, 16).ok());
        let (function, device, bus) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Self {
            name: name_of(slot, vendor).unwrap_or_else(|| "Display Adapter".to_owned()),
            vendor,
            device: half("device")?,
            subsystem_vendor: half("subsystem_vendor").unwrap_or_default(),
            subsystem: half("subsystem_device").unwrap_or_default(),
            revision: number(folder, "revision").unwrap_or_default() as u8,
            place: [bus, device, function],
            memory: memory_of(slot, folder, vendor),
            driver_version: driver_version(vendor),
        })
    }

    /// The cards programs may use: the one the person chose, then the one with
    /// the most memory.
    #[must_use]
    pub fn all() -> &'static [Self] {
        static CARDS: OnceLock<Vec<Card>> = OnceLock::new();
        CARDS.get_or_init(|| {
            let nodes = fs::read_dir("/sys/class/drm").into_iter().flatten();
            let is_renderer = |path: &PathBuf| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| name.starts_with("renderD"))
            };
            let mut cards: Vec<Self> = nodes
                .flatten()
                .map(|node| node.path())
                .filter(is_renderer)
                .filter_map(|node| fs::canonicalize(node.join("device")).ok())
                .filter_map(|folder| Self::at(&folder))
                .collect();
            let chosen = preferences().card;
            cards.sort_by_key(|card| (Some(card.place) != chosen, Reverse(card.memory)));
            cards
        })
    }

    /// The card with the numbers of its vendor and device.
    #[must_use]
    pub fn with_numbers(vendor: u32, device: u32) -> Option<&'static Self> {
        let is_it =
            |card: &&Self| u32::from(card.vendor) == vendor && u32::from(card.device) == device;
        Self::all().iter().find(is_it)
    }

    /// What it is as a device, without which of its kind.
    #[must_use]
    pub fn short_id(&self) -> String {
        let [exact, ..] = self.hardware_ids();
        exact
    }

    pub(crate) fn hardware_ids(&self) -> [String; 4] {
        let base = format!("PCI\\VEN_{:04X}&DEV_{:04X}", self.vendor, self.device);
        let subsystem = format!(
            "{base}&SUBSYS_{:04X}{:04X}",
            self.subsystem, self.subsystem_vendor
        );
        [
            format!("{subsystem}&REV_{:02X}", self.revision),
            subsystem,
            format!("{base}&CC_030000"),
            format!("{base}&CC_0300"),
        ]
    }

    pub(crate) fn service(&self) -> &'static str {
        match self.vendor {
            vendor::NVIDIA => "nvlddmkm",
            vendor::AMD => "amduw23g",
            vendor::INTEL => "igfxn",
            _ => "BasicDisplay",
        }
    }

    pub(crate) fn driver_version_text(&self) -> String {
        self.driver_version.map(|part| part.to_string()).join(".")
    }
}
