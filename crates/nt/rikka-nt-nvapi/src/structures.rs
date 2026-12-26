//! The structures programs exchange with NVAPI.
//!
//! The first word of each tells its version and its length. Later versions only
//! add fields at the end, so each structure here is the latest and shorter ones
//! are its beginning.

use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{User, copy_in, copy_out};

use crate::status::{Answer, Status};

/// A version of a structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub number: u16,
    pub len: u16,
}

impl Version {
    /// The word structures of this version begin with, `MAKE_NVAPI_VERSION`.
    #[must_use]
    pub const fn word(self) -> u32 {
        (self.number as u32) << 16 | self.len as u32
    }
}

const fn version(number: u16, len: u16) -> Version {
    Version { number, len }
}

/// A structure that begins with the word of its version.
pub trait Structure: Plain {
    const VERSIONS: &'static [Version];
}

#[derive(Debug)]
pub(crate) struct Lent<T> {
    at: User<T>,
    len: usize,
    pub(crate) value: T,
}

impl<T: Structure> Lent<T> {
    pub(crate) fn take(at: User<T>) -> Result<Self, Status> {
        let word = at.cast::<u32>().read()?;
        let version = T::VERSIONS.iter().find(|version| version.word() == word);
        let len = usize::from(version.ok_or(Status::IncompatibleStructVersion)?.len);
        let mut value = unsafe { std::mem::zeroed::<T>() };
        copy_in(at.address(), beginning_mut(&mut value, len))?;
        Ok(Self { at, len, value })
    }

    pub(crate) fn give_back(&self) -> Answer {
        Ok(self.write()?)
    }

    fn write(&self) -> Result<(), NtStatus> {
        copy_out(self.at.address(), beginning(&self.value, self.len))
    }

    pub(crate) fn word(&self) -> u32 {
        let word = beginning(&self.value, size_of::<u32>()).first_chunk();
        word.map_or(0, |word| u32::from_le_bytes(*word))
    }
}

fn beginning<T: Plain>(value: &T, len: usize) -> &[u8] {
    let len = len.min(size_of::<T>());
    unsafe { std::slice::from_raw_parts(std::ptr::from_ref(value).cast(), len) }
}

fn beginning_mut<T: Plain>(value: &mut T, len: usize) -> &mut [u8] {
    let len = len.min(size_of::<T>());
    unsafe { std::slice::from_raw_parts_mut(std::ptr::from_mut(value).cast(), len) }
}

/// `NvAPI_ShortString`.
pub type ShortText = [u8; 64];

/// `NvAPI_UnicodeString`.
pub type WideText = [u16; 2048];

pub(crate) fn short_text(text: &str) -> ShortText {
    let mut units = [0; size_of::<ShortText>()];
    let len = text.len().min(units.len() - 1);
    units[..len].copy_from_slice(&text.as_bytes()[..len]);
    units
}

pub(crate) fn wide_text(text: &str) -> WideText {
    let mut units = [0; 2048];
    let len = units.len() - 1;
    for (unit, given) in units[..len].iter_mut().zip(text.encode_utf16()) {
        *unit = given;
    }
    units
}

pub(crate) fn text_of(units: &[u16]) -> String {
    let end = units.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&units[..end.unwrap_or(units.len())])
}

macro_rules! structures {
    ($($(#[$note:meta])* $name:ident [$($number:literal: $len:literal),+] {
        $($field:ident: $type:ty,)*
    })*) => {
        $(
            $(#[$note])*
            #[derive(Clone, Copy, Debug)]
            #[repr(C)]
            pub struct $name {
                pub word: u32,
                $(pub $field: $type,)*
            }

            unsafe impl Plain for $name {}

            impl Structure for $name {
                const VERSIONS: &'static [Version] = &[$(version($number, $len)),+];
            }
        )*
    };
}

structures! {
    MemoryInfo [1: 20, 2: 24, 3: 32] {
        dedicated: u32,
        available: u32,
        system: u32,
        shared: u32,
        free: u32,
        evicted: u32,
        eviction_count: u32,
    }

    WideMemoryInfo [1: 80] {
        padding: u32,
        dedicated: u64,
        available: u64,
        system: u64,
        shared: u64,
        free: u64,
        evicted: u64,
        eviction_count: u64,
        promoted: u64,
        promotion_count: u64,
    }

    DisplayDriver [1: 140] {
        version: u32,
        change: u32,
        branch: ShortText,
        adapter: ShortText,
    }

    DriverInfo [1: 76, 2: 144] {
        version: u32,
        branch: ShortText,
        flags: u32,
        base_branch: ShortText,
        reserved: u32,
    }

    ArchInfo [1: 16, 2: 16] {
        architecture: u32,
        implementation: u32,
        revision: u32,
    }

    DisplayId [1: 16, 3: 16] {
        connector: u32,
        id: u32,
        flags: u32,
    }

    DynamicStates [1: 72] {
        flags: u32,
        engines: [[u32; 2]; 8],
    }

    Usages [1: 136] {
        shares: [u32; 33],
    }

    ThermalSettings [1: 68, 2: 68] {
        count: u32,
        sensors: [Sensor; 3],
    }

    ClockFrequencies [1: 264, 2: 264, 3: 264] {
        kind: u32,
        clocks: [[u32; 2]; 32],
    }

    PowerStates [1: 7316, 2: 7416, 3: 7416] {
        flags: u32,
        count: u32,
        clock_count: u32,
        voltage_count: u32,
        states: [PowerState; 16],
        extra_voltages: [u32; 25],
    }

    Edid [1: 260, 2: 264, 3: 272] {
        data: [u8; 256],
        len: u32,
        id: u32,
        offset: u32,
    }

    HdrCapabilities [1: 36, 2: 60, 3: 64] {
        flags: u32,
        descriptor: u32,
        display: [u16; 12],
        dolby_vision: [u32; 6],
        hdr10_plus: u32,
    }

    HdrColor [1: 40, 2: 52] {
        command: u32,
        mode: u32,
        descriptor: u32,
        mastering: [u16; 12],
        format: u32,
        range: u32,
        depth: u32,
    }

    SliState [1: 28, 1: 32] {
        most_groups: u32,
        groups: u32,
        current: u32,
        next: u32,
        previous: u32,
        is_new: u32,
        linked_for_headset: u32,
    }

    SleepStatus [1: 136] {
        has_low_latency: u8,
        has_variable_refresh: u8,
        has_forced_sync: u8,
        padding: u8,
        interval: u32,
        sleeps_itself: u8,
        flips_independently: u8,
        generated: u8,
        generates_dynamically: u8,
        target: u32,
        reserved: [u32; 29],
    }

    SleepMode [1: 44] {
        has_low_latency: u8,
        has_boost: u8,
        padding: [u8; 2],
        interval: u32,
        uses_markers: u8,
        keeps_queue_short: u8,
        reserved: [u8; 30],
    }

    LatencyMarker [1: 88] {
        padding: u32,
        frame: u64,
        kind: u32,
        reserved: [u32; 17],
    }

    AsideMarker [1: 96] {
        padding: u32,
        frame: u64,
        kind: u32,
        padding_after: u32,
        presented: u64,
        reserved: [u32; 16],
    }

    LatencyResult [1: 15400] {
        padding: u32,
        frames: [FrameReport; 64],
        reserved: [u32; 8],
    }

    Profile [1: 4116] {
        name: WideText,
        support: u32,
        is_predefined: u32,
        application_count: u32,
        setting_count: u32,
    }

    Application [1: 12296, 2: 16392, 3: 16396, 4: 20492] {
        is_predefined: u32,
        name: WideText,
        friendly_name: WideText,
        launcher: WideText,
        file_in_folder: WideText,
        flags: u32,
        command_line: WideText,
    }

    Setting [1: 12320] {
        name: WideText,
        id: u32,
        kind: u32,
        location: u32,
        is_predefined: u32,
        has_predefined: u32,
        predefined: [u32; 1025],
        current: [u32; 1025],
    }
}

/// One of [`LatencyResult`], in microseconds.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct FrameReport {
    pub frame: u64,
    pub input: u64,
    pub simulation: [u64; 2],
    pub submission: [u64; 2],
    pub presentation: [u64; 2],
    pub driver: [u64; 2],
    pub queue: [u64; 2],
    pub drawing: [u64; 2],
    pub active: u32,
    pub since_last: u32,
    pub camera: u64,
    pub copy_between_cards: u32,
    pub generation: u32,
    pub reserved: [u32; 26],
}

/// One of [`PowerStates`].
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct PowerState {
    pub number: u32,
    pub flags: u32,
    pub clocks: [ClockRange; 8],
    pub voltages: [[u32; 6]; 4],
}

/// How fast a clock may be in a [`PowerState`], in kilohertz.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ClockRange {
    pub clock: u32,
    pub is_range: u32,
    pub flags: u32,
    pub change: [i32; 3],
    pub lowest: u32,
    pub highest: u32,
    pub voltages: [u32; 3],
}

/// A sensor in [`ThermalSettings`], in degrees Celsius.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Sensor {
    pub controller: i32,
    pub lowest: i32,
    pub highest: i32,
    pub current: i32,
    pub target: i32,
}
