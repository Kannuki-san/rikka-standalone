use std::sync::Arc;

use rikka_nt_abi::{Handle, NtStatus};

use super::arguments::{DONE, Flag, Reply};
use super::fields::Fields;
use crate::cpu::User;
use crate::objects::{Foreign, Object};
use crate::power::{Speed, Supply};
use crate::process::Process;
use crate::session::Session;
use crate::states::{Instance, StateName};
use crate::topology::Topology;

mod level {
    pub(super) const CAPABILITIES: u32 = 4;
    pub(super) const BATTERY: u32 = 5;
    pub(super) const PROCESSORS: u32 = 11;
    pub(super) const IDLENESS: u32 = 12;
    pub(super) const LAST_WAKE_TIME: u32 = 14;
    pub(super) const LAST_SLEEP_TIME: u32 = 15;
    pub(super) const EXECUTION_STATE: u32 = 16;
    pub(super) const CREATE_REQUEST: u32 = 43;
    pub(super) const CHANGE_REQUEST: u32 = 44;
    pub(super) const PROCESSORS_OF_GROUP: u32 = 46;
    pub(super) const SETTING_STATE: u32 = 58;
    pub(super) const SETTING: u32 = 59;
    pub(super) const PLATFORM: u32 = 66;
    pub(super) const ROLE: u32 = 75;
    pub(super) const FEATURE: u32 = 87;
}

const REQUEST_KIND: &str = "PowerRequest";
const PRIVILEGE_NOT_HELD: NtStatus = NtStatus(0xc000_0061);

fn capabilities() -> Fields {
    const BATTERIES_AT: usize = 30;
    const LEN: usize = 76;
    let has_battery = Supply::now().battery.is_some();
    Fields::default()
        .bytes(&[1, 0, has_battery.into(), 0, 0, 0, 0, 1])
        .until(BATTERIES_AT)
        .byte(has_battery.into())
        .until(LEN)
}

fn battery() -> Fields {
    const UNKNOWN: u32 = u32::MAX;
    const SECONDS_PER_HOUR: u64 = 3600;
    let supply = Supply::now();
    let battery = supply.battery.unwrap_or_default();
    let time_left = match (battery.is_discharging, battery.rate) {
        (false, _) | (true, 0) => UNKNOWN,
        (true, rate) => (u64::from(battery.remaining) * SECONDS_PER_HOUR / u64::from(rate)) as u32,
    };
    let rate = if battery.is_discharging {
        battery.rate.wrapping_neg()
    } else {
        battery.rate
    };
    Fields::default()
        .byte(supply.is_on_mains.into())
        .byte(supply.battery.is_some().into())
        .byte(battery.is_charging.into())
        .byte(battery.is_discharging.into())
        .half(0)
        .half(battery.capacity)
        .half(battery.remaining)
        .half(rate)
        .half(time_left)
        .half(0)
        .half(0)
}

fn processors() -> Fields {
    let numbered = (0..).zip(Topology::current().hosts());
    numbered.fold(Fields::default(), |fields, (processor, host)| {
        let speed = Speed::of(*host);
        fields
            .half(processor)
            .half(speed.highest)
            .half(speed.current)
            .half(speed.highest)
            .half(0)
            .half(0)
    })
}

fn create_request(to: User<u8>, len: u32) -> Reply {
    if (len as usize) < size_of::<Handle>() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    let request = Object::Foreign(Foreign {
        kind: REQUEST_KIND,
        data: Arc::new(()),
    });
    const ALL_ACCESS: u32 = 0x001f_0003;
    let handles = &Process::current().handles;
    to.cast()
        .write(handles.insert(Arc::new(request), ALL_ACCESS, false))?;
    DONE
}

fn change_request(from: User<u8>) -> Reply {
    const DISPLAY: u32 = 0;
    let request = from.cast::<Handle>().read()?;
    let kind = from.byte_offset(8).cast::<u32>().read()?;
    let is_set = from.byte_offset(12).read()? != 0;
    let process = Process::current();
    match &*process.handles.get(request)? {
        Object::Foreign(foreign) if foreign.kind == REQUEST_KIND => {}
        _ => return Err(NtStatus::OBJECT_TYPE_MISMATCH),
    }
    if kind == DISPLAY {
        process.wishes.request_display(is_set);
    }
    DONE
}

pub(super) fn query(level: u32, from: User<u8>, from_len: u32, to: User<u8>, len: u32) -> Reply {
    let fields = match level {
        level::CAPABILITIES => capabilities(),
        level::BATTERY => battery(),
        level::PROCESSORS => processors(),
        level::PROCESSORS_OF_GROUP => {
            if from_len as usize != size_of::<u16>() || from.cast::<u16>().read()? != 0 {
                return Err(NtStatus::INVALID_PARAMETER);
            }
            processors()
        }
        level::IDLENESS => Fields::default()
            .half(100)
            .half(0)
            .half(0)
            .byte(1)
            .until(16),
        level::LAST_WAKE_TIME | level::LAST_SLEEP_TIME => Fields::default().word(0),
        level::EXECUTION_STATE => Fields::default().half(Process::current().wishes.state()),
        level::SETTING_STATE => Fields::default().word(setting_state(from, from_len)?.0),
        level::SETTING => {
            let setting = from.cast::<Guid>().read()?;
            let value = setting_value(&setting).unwrap_or(vec![0; 4]);
            Fields::default()
                .half(0)
                .half(FIRST_STAMP)
                .half(value.len() as u32)
                .bytes(&value)
                .until(len as usize)
        }
        level::FEATURE => Fields::default().until(len as usize),
        level::PLATFORM => Fields::default().byte(0),
        level::ROLE => {
            const DESKTOP: u32 = 1;
            const MOBILE: u32 = 2;
            let has_battery = Supply::now().battery.is_some();
            Fields::default().half(if has_battery { MOBILE } else { DESKTOP })
        }
        level::CREATE_REQUEST => return create_request(to, len),
        level::CHANGE_REQUEST => return change_request(from),
        level => {
            tracing::debug!(level, from_len, "unknown power information");
            crate::cpu::trace_caller(NtStatus::NOT_SUPPORTED);
            return Err(NtStatus::NOT_SUPPORTED);
        }
    };
    let bytes = fields.into_bytes();
    if (len as usize) < bytes.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(&bytes)?;
    DONE
}

pub(super) fn set_execution_state(wanted: u32, previous: User<u32>) -> Reply {
    const LASTS: u32 = 0x8000_0000;
    const NEEDS_SYSTEM: u32 = 1;
    let wishes = &Process::current().wishes;
    let before = if wanted & LASTS != 0 {
        wishes.set_state(wanted)
    } else {
        wishes.state()
    };
    previous.write(before | LASTS | NEEDS_SYSTEM)?;
    DONE
}

type Guid = [u8; 16];

const FIRST_STAMP: u32 = 1;

fn setting_value(setting: &Guid) -> Option<Vec<u8>> {
    const POWER_SOURCE: u128 = 0x5d3e_9a59_e9d5_4b00_a6bd_ff34_ff51_6548;
    const BATTERY_LEFT: u128 = 0xa7ad_8041_b45a_4cae_87a3_eecb_b468_a9e1;
    const MONITOR_IS_ON: u128 = 0x0273_1015_4510_4526_99e6_e5a1_7ebd_1aea;
    const CONSOLE_DISPLAY: u128 = 0x6fe6_9556_704a_47a0_8f24_c28d_936f_da47;
    const SESSION_DISPLAY: u128 = 0x2b84_c20e_ad23_4ddf_93db_05ff_bd7e_fca5;
    const LID_IS_OPEN: u128 = 0xba3e_0f4d_b817_4094_a2d1_d563_79e6_a0f3;
    const SAVES_POWER: u128 = 0xe009_58c0_c213_4ace_ac77_fecc_ed2e_eea5;
    const SCHEME: u128 = 0x245d_8541_3943_4422_b025_13a7_84f6_79b7;
    const BALANCED: u128 = 0x381b_4222_f694_41f0_9685_ff5b_b260_df2e;
    let supply = Supply::now();
    let value = match canonical(setting) {
        POWER_SOURCE => u32::from(!supply.is_on_mains),
        BATTERY_LEFT => supply.battery.map_or(100, |battery| {
            let capacity = u64::from(battery.capacity).max(1);
            (u64::from(battery.remaining) * 100 / capacity).min(100) as u32
        }),
        MONITOR_IS_ON | CONSOLE_DISPLAY | SESSION_DISPLAY | LID_IS_OPEN => 1,
        SAVES_POWER => 0,
        SCHEME => return Some(canonical_bytes(BALANCED).to_vec()),
        _ => return None,
    };
    Some(value.to_le_bytes().to_vec())
}

pub(crate) fn canonical_bytes(guid: u128) -> Guid {
    let mut bytes = guid.to_be_bytes();
    bytes[0..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    bytes
}

fn canonical(guid: &Guid) -> u128 {
    u128::from_be_bytes(canonical_bytes(u128::from_be_bytes(*guid)))
}

fn setting_state(from: User<u8>, len: u32) -> Result<StateName, NtStatus> {
    const SOURCES: usize = 2;
    if (len as usize) < size_of::<Guid>() {
        return Ok(StateName::of_setting(0));
    }
    let setting = from.cast::<Guid>().read()?;
    let number = canonical(&setting);
    let name = StateName::of_setting((number >> 64 ^ number) as u64);
    let key = (name, Instance::Everyone);
    let states = &Session::current().states;
    if !states.is_published(&key)
        && let Some(value) = setting_value(&setting)
    {
        let record = Fields::default()
            .half(FIRST_STAMP)
            .half(value.len() as u32)
            .bytes(&value)
            .into_bytes();
        states.publish(key, record.repeat(SOURCES), None)?;
    }
    Ok(name)
}

pub(super) fn refuse_power_change(_action: u32) -> Reply {
    Err(PRIVILEGE_NOT_HELD)
}

pub(super) fn device_state(device: Handle, to: User<u32>) -> Reply {
    const FULLY_ON: u32 = 1;
    Process::current().handles.get(device)?;
    to.write(FULLY_ON)?;
    DONE
}

pub(super) fn is_resumed_by_itself() -> bool {
    false
}

const FINEST_RESOLUTION: u32 = 5000;
const COARSEST_RESOLUTION: u32 = 156_250;

pub(super) fn timer_resolution(
    coarsest: User<u32>,
    finest: User<u32>,
    current: User<u32>,
) -> Reply {
    coarsest.write(COARSEST_RESOLUTION)?;
    finest.write(FINEST_RESOLUTION)?;
    current.write(FINEST_RESOLUTION)?;
    DONE
}

pub(super) fn set_timer_resolution(_wanted: u32, Flag(_is_set): Flag, current: User<u32>) -> Reply {
    current.write(FINEST_RESOLUTION)?;
    DONE
}
