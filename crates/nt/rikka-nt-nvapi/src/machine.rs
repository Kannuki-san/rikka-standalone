use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_kernel::subsystem::Card;
use rikka_nt_shared::Private;
use rikka_nvml::{Device, Nvml};

use crate::chip::Chip;
use crate::status::{Answer, Status};
use crate::version::DriverVersion;

const DRIVER: &str = "/sys/module/nvidia/version";
const NVIDIA: u16 = 0x10de;

#[derive(Debug)]
pub(crate) struct Gpu {
    pub(crate) index: usize,
    pub(crate) card: &'static Card,
    nvml: &'static Nvml,
}

fn cards() -> impl Iterator<Item = &'static Card> {
    Card::all().iter().filter(|card| card.vendor == NVIDIA)
}

pub(crate) fn has_cards() -> bool {
    Path::new(DRIVER).exists() && cards().next().is_some()
}

pub(crate) fn driver_version() -> Option<[u16; 4]> {
    cards().next().map(|card| card.driver_version)
}

static GPUS: OnceLock<Vec<Gpu>> = OnceLock::new();

static USERS: AtomicU32 = AtomicU32::new(0);

fn open() -> Vec<Gpu> {
    static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
    let _private = Private::enter();
    let nvml = NVML.get_or_init(|| {
        rikka_nvml::load()
            .inspect_err(|error| tracing::error!(%error, "failed to load the driver's library"))
            .ok()
    });
    let Some(nvml) = nvml else {
        return Vec::new();
    };
    let gpu = |(index, card)| Gpu { index, card, nvml };
    cards().enumerate().map(gpu).collect()
}

pub(crate) fn initialize() -> Answer {
    if !has_cards() || GPUS.get_or_init(open).is_empty() {
        return Err(Status::NvidiaDeviceNotFound);
    }
    USERS.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub(crate) fn unload() -> Answer {
    let fewer = |users: u32| users.checked_sub(1);
    USERS
        .try_update(Ordering::Relaxed, Ordering::Relaxed, fewer)
        .map(drop)
        .map_err(|_| Status::ApiNotInitialized)
}

pub(crate) fn gpus() -> Result<&'static [Gpu], Status> {
    if USERS.load(Ordering::Relaxed) == 0 {
        return Err(Status::ApiNotInitialized);
    }
    GPUS.get().map(Vec::as_slice).ok_or(Status::Error)
}

impl Gpu {
    pub(crate) fn first() -> Result<&'static Self, Status> {
        gpus()?.first().ok_or(Status::NvidiaDeviceNotFound)
    }

    pub(crate) fn device(&self) -> Result<Device<'static>, Status> {
        Ok(self.nvml.device_by_pci_bus_id(self.slot())?)
    }

    pub(crate) fn slot(&self) -> String {
        let [bus, device, function] = self.card.place;
        format!("0000:{bus:02x}:{device:02x}.{function}")
    }

    pub(crate) fn driver_version(&self) -> DriverVersion {
        DriverVersion::from_windows(self.card.driver_version)
    }

    pub(crate) fn chip(&self) -> Result<Chip, Status> {
        const MODEL: &str = "E:ID_MODEL_FROM_DATABASE=";
        let known = fs::read_to_string(format!("/run/udev/data/+pci:{}", self.slot()));
        let named = known.ok().and_then(|known| {
            let model = known.lines().find_map(|line| line.strip_prefix(MODEL))?;
            Chip::named(model)
        });
        if let Some(chip) = named {
            return Ok(chip);
        }
        let generation = self.device()?.architecture()?.as_c();
        Chip::first_of(generation).ok_or(Status::NotSupported)
    }
}
