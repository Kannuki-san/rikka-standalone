use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{User, copy_out, driver_functions};

use super::formats::{LegacyFormat, number, samples};
use super::{device, function_table, old, result, video};
use crate::driver::fields::{Fields, write_pointer, write_table};
use crate::gpu::Gpu;

const VERSION: u32 = 0x2003;

fn functions() -> Result<&'static [u64], NtStatus> {
    static FUNCTIONS: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    FUNCTIONS
        .get_or_init(|| {
            driver_functions(function_table! {
                GetCaps => capabilities,
                CreateDevice => device::create,
                CloseAdapter => close,
            })
        })
        .as_deref()
        .map_err(|status| *status)
}

pub(in crate::driver) fn open(request: u64) -> u32 {
    const ADAPTER: u64 = 4;
    let done = || {
        let mut asked = Fields::new(request);
        let adapter = asked.skip_pointer();
        let [interface, version] = asked.words()?;
        tracing::debug!(interface, version, "Direct3D 9 opens the adapter");
        asked.pointer()?;
        let functions_at = asked.pointer()?;
        write_table(functions_at, functions()?)?;
        User::new(asked.place()).write(VERSION)?;
        write_pointer(adapter, ADAPTER)
    };
    result::of(done())
}

fn close(_adapter: u64) -> u32 {
    result::OK
}

mod question {
    pub(super) const DIRECT_DRAW: u32 = 1;
    pub(super) const DIRECT_DRAW_MODE: u32 = 2;
    pub(super) const FORMAT_COUNT: u32 = 3;
    pub(super) const FORMATS: u32 = 4;
    pub(super) const SAMPLE_QUALITY: u32 = 5;
    pub(super) const QUERY_COUNT: u32 = 6;
    pub(super) const QUERIES: u32 = 7;
    pub(super) const VERSION_3: u32 = 8;
    pub(super) const EXTENDED: [u32; 3] = [9, 10, 11];
    pub(super) const VERSION_8: u32 = 12;
    pub(super) const VERSION_9: u32 = 13;
    pub(super) const EXTENSION_COUNT: u32 = 31;
    pub(super) const GAMMA: u32 = 34;
    pub(super) const PROTECTION: u32 = 42;
}

const QUERIES: [u32; 5] = [8, 9, 10, 11, 12];

const ABILITIES: [u32; 1] = [number::ALPHA_TO_COVERAGE];

fn formats(gpu: &Gpu) -> Vec<[u32; 5]> {
    const PLAIN: u32 = 0x4000;
    let of = |format: &LegacyFormat| {
        let operations = format.operations(gpu);
        let has_samples = operations & 0x48 != 0;
        let kinds = if has_samples {
            format.sample_kinds(gpu)
        } else {
            0
        };
        [format.number, operations, kinds, kinds, format.told_bits()]
    };
    let ability = |number: &u32| [*number, PLAIN, 0, 0, 0];
    LegacyFormat::all()
        .iter()
        .map(of)
        .filter(|[_, operations, ..]| *operations != 0)
        .chain(ABILITIES.iter().map(ability))
        .collect()
}

fn bytes_of(words: &[u32], most: usize) -> Vec<u8> {
    let bytes = words.iter().flat_map(|word| word.to_le_bytes());
    bytes.take(most).collect()
}

fn capabilities(_adapter: u64, request: u64) -> u32 {
    let done = || {
        let mut asked = Fields::new(request);
        let kind = asked.word()?;
        let (input, data) = (asked.pointer()?, asked.pointer()?);
        let len = asked.word()? as usize;
        let gpu = Gpu::current().ok_or(NtStatus::NOT_FOUND)?;
        tracing::debug!(kind, len, "Direct3D 9 capability");
        let words: Vec<u32> = match kind {
            question::DIRECT_DRAW => old::DIRECT_DRAW.to_vec(),
            question::DIRECT_DRAW_MODE => vec![0; len / 4],
            question::VERSION_3 => old::first_version(&abilities(gpu)),
            kind if question::EXTENDED.contains(&kind) => {
                old::extended(&abilities(gpu), len as u32)
            }
            question::FORMAT_COUNT => vec![formats(gpu).len() as u32],
            question::FORMATS => formats(gpu).concat(),
            question::SAMPLE_QUALITY => {
                const QUALITIES_AT: usize = 3;
                let [format, _, kind] = Fields::new(data).words()?;
                let count = quality_count(gpu, format, kind);
                return User::new(data).at(QUALITIES_AT).write(count);
            }
            question::QUERY_COUNT => vec![QUERIES.len() as u32],
            question::QUERIES => QUERIES.to_vec(),
            question::VERSION_8 | question::VERSION_9 => abilities(gpu).to_vec(),
            question::GAMMA | question::PROTECTION => vec![0; len / 4],
            question::EXTENSION_COUNT => vec![0],
            _ => {
                if let Some(answer) = video::answer(kind, input) {
                    return copy_out(data, &bytes_of(&answer?, len));
                }
                tracing::debug!(kind, "unknown capability");
                return Err(NtStatus::NOT_SUPPORTED);
            }
        };
        copy_out(data, &bytes_of(&words, len))
    };
    match done() {
        Ok(()) => result::OK,
        Err(_) => result::INVALID_ARGUMENT,
    }
}

fn quality_count(gpu: &Gpu, format: u32, kind: u32) -> u32 {
    const ANY: u32 = 1;
    let Some(format) = LegacyFormat::find(format) else {
        return 0;
    };
    let kinds = format.sample_kinds(gpu);
    match kind {
        0 => 1,
        ANY => (kinds & !1).count_ones(),
        kind => u32::from(kinds & 1 << (samples(kind, 0) - 1) != 0 && kind.is_power_of_two()),
    }
}

const WORDS: usize = 76;

fn abilities(gpu: &Gpu) -> [u32; WORDS] {
    let limits = &gpu.properties.limits;
    let largest = limits.max_image_dimension_2d.min(16384);
    let largest_space = limits.max_image_dimension_3d.min(2048);
    let largest_point = limits.point_size_range[1].min(256.0);
    const FILTERS: u32 = 0x0703_0700;
    const ADDRESSES: u32 = 0x3f;
    const BLENDS: u32 = 0x3fff;
    const COMPARISONS: u32 = 0xff;
    const FAR: f32 = 1e8;
    const FARTHEST: f32 = 1e10;
    const HARDWARE: u32 = 1;
    const TELLS_LINES: u32 = 0x2_0000;
    const HAS_VIDEO: u32 = 0x100;
    [
        HARDWARE,
        0,
        TELLS_LINES | HAS_VIDEO,
        0x6002_0000,
        0x3a0,
        0x8000_000f,
        1,
        0x0e1b_bef0,
        0x3f_eff2,
        0x0f73_2191,
        COMPARISONS,
        BLENDS,
        BLENDS,
        COMPARISONS,
        0x8_4208,
        0x1_ec45,
        FILTERS,
        FILTERS,
        FILTERS,
        ADDRESSES,
        ADDRESSES,
        0x1f,
        largest,
        largest,
        largest_space,
        8192,
        largest,
        gpu.most_anisotropy(),
        FARTHEST.to_bits(),
        (-FAR).to_bits(),
        (-FAR).to_bits(),
        FAR.to_bits(),
        FAR.to_bits(),
        0,
        0x1ff,
        0x10_0008,
        0x3fe_ffff,
        8,
        8,
        0x13b,
        8,
        6,
        4,
        255,
        largest_point.to_bits(),
        0x55_5555,
        0xff_ffff,
        16,
        508,
        0xfffe_0300,
        256,
        0xffff_0300,
        f32::MAX.to_bits(),
        0x51,
        0,
        0,
        0,
        0,
        1,
        0x3ff,
        4,
        0x300_0300,
        1,
        24,
        32,
        4,
        0x1f,
        24,
        32,
        4,
        512,
        0x303_0300,
        0xffff,
        0xffff,
        4096,
        4096,
    ]
}
