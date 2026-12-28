use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{Card, copy_out};

use crate::gpu::Gpu;
use crate::swapchain::screen;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Adapter {
    Card,
    StandIn,
}

impl Adapter {
    pub(crate) const ALL: [Self; 2] = [Self::Card, Self::StandIn];

    pub(crate) fn handle(self) -> u32 {
        match self {
            Self::Card => 0x4000_0040,
            Self::StandIn => 0x4000_0080,
        }
    }

    pub(crate) fn from_handle(handle: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|adapter| adapter.handle() == handle)
    }

    pub(crate) fn identifier(self) -> [u32; 2] {
        match self {
            Self::Card => AdapterDescription::IDENTIFIER,
            Self::StandIn => [0x0001_3a40, 0],
        }
    }

    pub(crate) fn from_identifier(identifier: [u32; 2]) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|adapter| adapter.identifier() == identifier)
    }

    pub(crate) fn source_count(self) -> u32 {
        match self {
            Self::Card => 1,
            Self::StandIn => 0,
        }
    }

    fn kind(self) -> u32 {
        const RENDERS: u32 = 1 << 0;
        const SHOWS: u32 = 1 << 1;
        const IS_SOFTWARE: u32 = 1 << 2;
        match self {
            Self::Card => RENDERS | SHOWS,
            Self::StandIn => RENDERS | IS_SOFTWARE,
        }
    }

    fn driver_path(self) -> &'static str {
        match self {
            Self::Card => "C:\\Windows\\System32\\rikkaumd.dll",
            Self::StandIn => "C:\\Windows\\System32\\d3d10warp.dll",
        }
    }

    fn unique_name(self) -> &'static str {
        match self {
            Self::Card => "{6d3f1c1e-52b4-4a0e-9a43-2f6b1a7c9e10}",
            Self::StandIn => "{6d3f1c1e-52b4-4a0e-9a43-2f6b1a7c9e11}",
        }
    }

    fn name(self, gpu: &Gpu) -> String {
        match self {
            Self::Card => gpu.name(),
            Self::StandIn => "Microsoft Basic Render Driver".to_owned(),
        }
    }

    fn numbers(self, gpu: &Gpu) -> [u32; 2] {
        match self {
            Self::Card => [gpu.properties.vendor_id, gpu.properties.device_id],
            Self::StandIn => [0x1414, 0x008c],
        }
    }
}

fn driver_version([vendor, device]: [u32; 2]) -> u64 {
    const UNKNOWN: [u16; 4] = [32, 0, 15, 0];
    let card = Card::with_numbers(vendor, device);
    let parts = card.map_or(UNKNOWN, |card| card.driver_version);
    parts
        .iter()
        .fold(0, |version, part| version << 16 | u64::from(*part))
}

const PATH_LEN: usize = 260;

mod question {
    pub(super) const DRIVER_NAME: u32 = 1;
    pub(super) const OPENGL_DRIVER: u32 = 2;
    pub(super) const MEMORY: u32 = 3;
    pub(super) const FLIP_QUEUE: u32 = 5;
    pub(super) const ADDRESS: u32 = 6;
    pub(super) const NAMES: u32 = 8;
    pub(super) const MODE: u32 = 9;
    pub(super) const DRIVER_MODEL: u32 = 13;
    pub(super) const KIND: u32 = 15;
    pub(super) const PREEMPTION: u32 = 17;
    pub(super) const DRIVER_VERSION: u32 = 18;
    pub(super) const DIRECT_FLIP: u32 = 19;
    pub(super) const VIRTUAL_MEMORY: u32 = 24;
    pub(super) const ENGINE: u32 = 25;
    pub(super) const INDEPENDENT_FLIP: u32 = 28;
    pub(super) const PHYSICAL_COUNT: u32 = 30;
    pub(super) const DEVICE_IDENTIFIERS: u32 = 31;
    pub(super) const MEMORY_UNIT: u32 = 34;
    pub(super) const REGISTRY: u32 = 48;
    pub(super) const RENDER_KIND: u32 = 57;
    pub(super) const RENDER_PREEMPTION: u32 = 58;

    pub(super) const UPDATE_STATUS: u32 = 11;
    pub(super) const RENDER_UPDATE_STATUS: u32 = 55;
    pub(super) const RENDER_DRIVER_MODEL: u32 = 56;
    pub(super) const UNIQUE_NAME: u32 = 60;
    pub(super) const DESCRIPTION: u32 = 65;
    pub(super) const RENDER_DESCRIPTION: u32 = 66;
    pub(super) const MEASUREMENTS: [u32; 3] = [61, 62, 63];

    pub(super) const SCHEDULING: u32 = 70;

    pub(super) const MISSING_ABILITIES: [u32; 23] = [
        20, 22, 23, 27, 35, 36, 37, 38, 39, 40, 43, 44, 45, 46, 59, 67, 68, 72, 73, 75, 76, 77, 79,
    ];
}

const BETWEEN_SUBMISSIONS: u32 = 100;
const RESETS_ENGINES: u32 = 1 << 2;
const HAS_WIDE_ATOMICS: u32 = 1 << 0;
const HAS_MEMORY_UNIT: u32 = 1 << 1;
const ADDRESS_BITS: u32 = 48;

const DRIVER_MODEL_3_2: u32 = 3200;

/// The adapter as the window manager describes it to programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterDescription {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    /// The version of the driver model, in hundredths.
    pub driver_model: u32,
}

impl AdapterDescription {
    /// The number that names the card, its low half first.
    pub const IDENTIFIER: [u32; 2] = [0x0001_36c0, 0];

    /// Describes the card there is, if any.
    pub fn current() -> Option<Self> {
        Self::of(Self::IDENTIFIER)
    }

    /// Describes the adapter a number names, if there is one.
    pub fn of(identifier: [u32; 2]) -> Option<Self> {
        let adapter = Adapter::from_identifier(identifier)?;
        let gpu = Gpu::current()?;
        let [vendor, device] = adapter.numbers(gpu);
        Some(Self {
            name: adapter.name(gpu),
            vendor,
            device,
            driver_model: DRIVER_MODEL_3_2,
        })
    }
}

fn text(text: &str, len: usize) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().take(len - 1).collect();
    units.resize(len, 0);
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}

fn halves(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn words(values: &[u64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub(crate) fn query(adapter: Adapter, asked: u32, to: u64, len: u32) -> Result<(), NtStatus> {
    let gpu = Gpu::current().ok_or(NtStatus::NOT_FOUND)?;
    tracing::debug!(asked, len, "adapter question");
    let answer = match asked {
        question::DRIVER_NAME => {
            const VERSION_LEN: u64 = 4;
            return copy_out(to + VERSION_LEN, &text(adapter.driver_path(), PATH_LEN));
        }
        question::OPENGL_DRIVER => {
            const FILE: &str = "C:\\Windows\\System32\\rikkaogl.dll";
            const INTERFACE_VERSION: u32 = 2;
            const SWAPS_ITSELF: u32 = 1;
            let mut answer = text(FILE, PATH_LEN);
            answer.extend(halves(&[INTERFACE_VERSION, SWAPS_ITSELF]));
            answer
        }
        question::MEMORY => {
            let (own, shared) = gpu.memory_sizes();
            words(&[own, 0, shared])
        }
        question::ADDRESS => halves(&[gpu.bus.number, gpu.bus.device, gpu.bus.function]),
        question::NAMES => {
            let name = adapter.name(gpu);
            [name.as_str(), "", "Integrated RAMDAC", name.as_str()]
                .iter()
                .flat_map(|part| text(part, PATH_LEN))
                .collect()
        }
        question::MODE => {
            const SOURCE_LEN: u64 = 4;
            const FORMAT: u32 = 22;
            const PROGRESSIVE: u32 = 1;
            const THOUSANDTHS: u32 = 1000;
            const UPRIGHT: u32 = 1;
            let mode = screen().ok_or(NtStatus::NOT_FOUND)?.mode();
            let answer = halves(&[
                mode.width,
                mode.height,
                FORMAT,
                mode.refresh / THOUSANDTHS,
                mode.refresh,
                THOUSANDTHS,
                PROGRESSIVE,
                UPRIGHT,
                0,
                0,
            ]);
            return copy_out(to + SOURCE_LEN, &answer);
        }
        question::REGISTRY => {
            const STATUS_AT: u64 = 540;
            const FAILED: u32 = 2;
            return copy_out(to + STATUS_AT, &halves(&[FAILED]));
        }
        question::DESCRIPTION | question::RENDER_DESCRIPTION => {
            text(&adapter.name(gpu), len as usize / 2)
        }
        asked if question::MEASUREMENTS.contains(&asked) => return Err(NtStatus::NOT_SUPPORTED),
        question::DRIVER_MODEL | question::RENDER_DRIVER_MODEL => halves(&[DRIVER_MODEL_3_2]),
        question::KIND | question::RENDER_KIND => halves(&[adapter.kind()]),
        question::FLIP_QUEUE => {
            const LONGEST: u32 = 3;
            halves(&[LONGEST, LONGEST, 0])
        }
        question::PREEMPTION | question::RENDER_PREEMPTION => {
            halves(&[BETWEEN_SUBMISSIONS, BETWEEN_SUBMISSIONS, RESETS_ENGINES])
        }
        question::DIRECT_FLIP | question::INDEPENDENT_FLIP => halves(&[1]),
        question::VIRTUAL_MEMORY => halves(&[HAS_WIDE_ATOMICS | HAS_MEMORY_UNIT]),
        question::ENGINE => {
            const ORDINAL_LEN: u64 = 4;
            const NAME_LEN: usize = 32;
            const DRAWS: u32 = 1;
            const HAS_VIRTUAL_MEMORY: [u8; 2] = [1, 0];
            let mut engine = halves(&[DRAWS]);
            engine.extend(text("3D", NAME_LEN));
            engine.extend(halves(&[0]));
            engine.extend(HAS_VIRTUAL_MEMORY);
            return copy_out(to + ORDINAL_LEN, &engine);
        }
        question::MEMORY_UNIT => halves(&[0, 0, ADDRESS_BITS]),
        question::SCHEDULING => {
            const IS_KNOWN: u32 = 1 << 0;
            const IS_ON: u32 = 1 << 1;
            const IS_USUAL: u32 = 1 << 2;
            halves(&[IS_KNOWN | IS_ON | IS_USUAL])
        }
        question::UPDATE_STATUS | question::RENDER_UPDATE_STATUS => halves(&[0]),
        question::UNIQUE_NAME => text(adapter.unique_name(), len as usize / 2),
        asked if question::MISSING_ABILITIES.contains(&asked) => vec![0; len as usize],
        question::DRIVER_VERSION => words(&[driver_version(adapter.numbers(gpu))]),
        question::PHYSICAL_COUNT => halves(&[1]),
        question::DEVICE_IDENTIFIERS => {
            const PCI: u32 = 1;
            const INDEX_LEN: u64 = 4;
            let [vendor, device] = adapter.numbers(gpu);
            let more = Card::with_numbers(vendor, device).map_or([0; 3], |card| {
                [
                    card.subsystem_vendor.into(),
                    card.subsystem.into(),
                    card.revision.into(),
                ]
            });
            let [maker, subsystem, revision] = more;
            let identifiers = [vendor, device, maker, subsystem, revision, PCI];
            return copy_out(to + INDEX_LEN, &halves(&identifiers));
        }
        _ => {
            tracing::warn!(asked, len, "unknown question about adapter");
            return Err(NtStatus::INVALID_PARAMETER);
        }
    };
    if answer.len() > len as usize {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    copy_out(to, &answer)
}
