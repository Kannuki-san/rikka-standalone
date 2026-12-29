use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::counter::cycles_a_second;
use crate::objects::Object;
use crate::ports::{Keeper, Port};
use crate::session::Session;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Supply {
    pub(crate) is_on_mains: bool,
    pub(crate) battery: Option<Battery>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Battery {
    pub(crate) is_charging: bool,
    pub(crate) is_discharging: bool,
    pub(crate) capacity: u32,
    pub(crate) remaining: u32,
    pub(crate) rate: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Speed {
    pub(crate) highest: u32,
    pub(crate) current: u32,
}

fn read(folder: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(name)).ok()?;
    Some(text.trim().to_owned())
}

fn number(folder: &Path, name: &str) -> Option<u64> {
    read(folder, name)?.parse().ok()
}

fn battery(folder: &Path) -> Option<Battery> {
    let voltage = number(folder, "voltage_now").unwrap_or_default();
    let measured = |energy: &str, charge: &str| {
        let direct = number(folder, energy).map(|value| value / 1000);
        direct.or_else(|| Some(number(folder, charge)? * voltage / 1_000_000_000))
    };
    let status = read(folder, "status")?;
    Some(Battery {
        is_charging: status == "Charging",
        is_discharging: status == "Discharging",
        capacity: measured("energy_full", "charge_full")? as u32,
        remaining: measured("energy_now", "charge_now")? as u32,
        rate: measured("power_now", "current_now").unwrap_or_default() as u32,
    })
}

impl Supply {
    pub(crate) fn now() -> Self {
        let folders = std::fs::read_dir("/sys/class/power_supply")
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect::<Vec<PathBuf>>();
        let of_kind = |kind: &'static str| {
            folders
                .iter()
                .filter(move |folder| read(folder, "type").is_some_and(|found| found == kind))
        };
        let batteries = of_kind("Battery")
            .filter(|folder| read(folder, "scope").is_none_or(|scope| scope != "Device"))
            .filter_map(|folder| battery(folder))
            .collect::<Vec<_>>();
        let sum = |value: fn(&Battery) -> u32| batteries.iter().map(value).sum::<u32>();
        let battery = (!batteries.is_empty()).then(|| Battery {
            is_charging: batteries.iter().any(|battery| battery.is_charging),
            is_discharging: batteries.iter().any(|battery| battery.is_discharging),
            capacity: sum(|battery| battery.capacity),
            remaining: sum(|battery| battery.remaining),
            rate: sum(|battery| battery.rate),
        });
        let is_supplied =
            of_kind("Mains").any(|folder| number(folder, "online").is_some_and(|value| value != 0));
        Self {
            is_on_mains: is_supplied || battery.is_none_or(|battery| !battery.is_discharging),
            battery,
        }
    }
}

impl Speed {
    pub(crate) fn of(host: u32) -> Self {
        const KILOHERTZ_PER_MEGAHERTZ: u64 = 1000;
        const HERTZ_PER_MEGAHERTZ: u64 = 1_000_000;
        let folder = format!("/sys/devices/system/cpu/cpu{host}/cpufreq");
        let folder = Path::new(&folder);
        let megahertz = |name: &str| Some((number(folder, name)? / KILOHERTZ_PER_MEGAHERTZ) as u32);
        let highest = megahertz("base_frequency")
            .unwrap_or_else(|| (cycles_a_second() / HERTZ_PER_MEGAHERTZ) as u32);
        Self {
            highest,
            current: megahertz("scaling_cur_freq").unwrap_or(highest),
        }
    }
}

pub(crate) const SERVICE_PORT: &str = "\\PowerPort";

pub(crate) const COORDINATOR_PORT: &str = "\\PdcPort";

pub(crate) fn service_port() -> Object {
    port(|message| vec![0; message.len()])
}

pub(crate) fn coordinator_port() -> Object {
    port(<[u8]>::to_vec)
}

fn port(answer: fn(&[u8]) -> Vec<u8>) -> Object {
    Object::Port(Port::kept_by(Keeper {
        connected: || {},
        answer,
    }))
}

#[derive(Debug, Default)]
pub(crate) struct Wishes {
    state: AtomicU32,
    displays: AtomicU32,
}

impl Wishes {
    pub(crate) fn state(&self) -> u32 {
        self.state.load(Ordering::Acquire)
    }

    pub(crate) fn set_state(&self, state: u32) -> u32 {
        self.change(|| self.state.swap(state, Ordering::AcqRel))
    }

    pub(crate) fn request_display(&self, is_set: bool) {
        self.change(|| self.count_display(is_set));
    }

    fn change<T>(&self, change: impl FnOnce() -> T) -> T {
        let before = self.wants_display();
        let changed = change();
        let after = self.wants_display();
        if before != after
            && let Some(subsystem) = &Session::current().subsystem
        {
            subsystem.keep_awake(after);
        }
        changed
    }

    fn count_display(&self, is_set: bool) {
        if is_set {
            self.displays.fetch_add(1, Ordering::AcqRel);
        } else {
            let less = |count: u32| Some(count.saturating_sub(1));
            let _ = self
                .displays
                .try_update(Ordering::AcqRel, Ordering::Acquire, less);
        }
    }

    pub(crate) fn wants_display(&self) -> bool {
        const DISPLAY_REQUIRED: u32 = 2;
        self.displays.load(Ordering::Acquire) > 0 || self.state() & DISPLAY_REQUIRED != 0
    }
}
