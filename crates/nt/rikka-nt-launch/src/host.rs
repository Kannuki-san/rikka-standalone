use std::fs;
use std::path::Path;

use rustix::process::{Resource, getrlimit};

const NTSYNC_DEVICE: &str = "/dev/ntsync";
const NTSYNC_KERNEL: (u32, u32) = (6, 14);
const DRM: &str = "/sys/class/drm";
const FULL_NICE_RANGE: u64 = 40;

/// Whether the machine has what waiting programs need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ntsync {
    Available,
    NotLoaded,
    KernelTooOld,
}

/// Whether threads get the priorities programs give them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priorities {
    Full,
    Limited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Amd,
    Intel,
    Nvidia,
    Other(u16),
}

/// A graphics card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// Its place, such as `0000:01:00.0`.
    pub slot: String,
    pub vendor: GpuVendor,
    pub device: u16,
}

/// What of the machine matters to programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub kernel: String,
    pub ntsync: Ntsync,
    pub priorities: Priorities,
    pub cards: Vec<Card>,
    pub has_wayland: bool,
}

impl Host {
    #[must_use]
    pub fn probe() -> Self {
        let kernel = rustix::system::uname();
        let kernel = kernel.release().to_string_lossy().into_owned();
        let ntsync = match fs::File::open(NTSYNC_DEVICE) {
            Ok(_) => Ntsync::Available,
            Err(_) if version(&kernel) >= NTSYNC_KERNEL => Ntsync::NotLoaded,
            Err(_) => Ntsync::KernelTooOld,
        };
        let limit = getrlimit(Resource::Nice).current;
        let priorities = if limit.is_none_or(|limit| limit >= FULL_NICE_RANGE) {
            Priorities::Full
        } else {
            Priorities::Limited
        };
        let display = std::env::var_os("WAYLAND_DISPLAY");
        Self {
            ntsync,
            priorities,
            cards: cards(Path::new(DRM)),
            has_wayland: display.is_some_and(|display| !display.is_empty()),
            kernel,
        }
    }

    #[must_use]
    pub fn has_gpu(&self, vendor: GpuVendor) -> bool {
        self.cards.iter().any(|card| card.vendor == vendor)
    }
}

fn version(release: &str) -> (u32, u32) {
    let mut numbers = release
        .split(|letter: char| !letter.is_ascii_digit())
        .filter_map(|part| part.parse().ok());
    let mut next = || numbers.next().unwrap_or_default();
    (next(), next())
}

fn cards(drm: &Path) -> Vec<Card> {
    let mut cards: Vec<Card> = Vec::new();
    for entry in fs::read_dir(drm).into_iter().flatten().flatten() {
        if !entry.file_name().to_string_lossy().starts_with("renderD") {
            continue;
        }
        let Ok(device) = fs::canonicalize(entry.path().join("device")) else {
            continue;
        };
        let number = |name: &str| {
            let text = fs::read_to_string(device.join(name)).ok()?;
            u16::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
        };
        let (Some(vendor), Some(id)) = (number("vendor"), number("device")) else {
            continue;
        };
        cards.push(Card {
            slot: device
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            vendor: match vendor {
                0x1002 => GpuVendor::Amd,
                0x8086 => GpuVendor::Intel,
                0x10de => GpuVendor::Nvidia,
                other => GpuVendor::Other(other),
            },
            device: id,
        });
    }
    cards.sort_by(|one, other| one.slot.cmp(&other.slot));
    cards
}
