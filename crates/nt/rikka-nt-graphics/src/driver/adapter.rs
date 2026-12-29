use std::sync::OnceLock;

use rikka_nt_abi::{NtStatus, flags_of};
use rikka_nt_kernel::subsystem::{User, driver_functions};

use super::fields::{Address, Fields, Request, requests, write_pointer, write_table};
use super::{d3d11, function_table, result};
use crate::gpu::Device;

const VERSION_2_1: u64 = 0x000b_0022_0002_0000;

requests! {
    GetCapabilities {
        kind: u32,
        information: Address,
        data: Address,
        len: u32,
    }
}

fn functions() -> Result<&'static [u64], NtStatus> {
    static FUNCTIONS: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    FUNCTIONS
        .get_or_init(|| {
            driver_functions(function_table! {
                CalcPrivateDeviceSize => d3d11::device_size,
                CreateDevice => d3d11::create_device,
                CloseAdapter => close,
                GetSupportedVersions => supported_versions,
                GetCaps => capabilities,
            })
        })
        .as_deref()
        .map_err(|status| *status)
}

pub(super) fn open(request: u64) -> u32 {
    const ADAPTER: u64 = 1;
    if Device::current().is_none() {
        return result::FAILED;
    }
    let done = || {
        let mut asked = Fields::new(request);
        asked.pointer()?;
        let adapter = asked.skip_pointer();
        let [_, _] = asked.words()?;
        asked.pointer()?;
        write_table(asked.pointer()?, functions()?)?;
        write_pointer(adapter, ADAPTER)
    };
    result::of(done())
}

fn close(_adapter: u64) -> u32 {
    result::OK
}

fn supported_versions(_adapter: u64, count: User<u32>, to: User<u64>) -> u32 {
    let is_told = match to.given() {
        Some(to) => to.write(VERSION_2_1).is_ok(),
        None => true,
    };
    if is_told && count.write(1).is_ok() {
        result::OK
    } else {
        result::INVALID_ARGUMENT
    }
}

fn capabilities(_adapter: u64, request: Request<GetCapabilities>) -> u32 {
    const THREADING: u32 = 128;
    const SHADER: u32 = 129;
    const PIPELINE: u32 = 130;
    const OPTIONS: u32 = 131;
    const ARCHITECTURE: u32 = 132;
    const MIN_PRECISION: u32 = 134;
    const TILES: u32 = 136;
    const CONSERVATIVE_RASTER: u32 = 143;
    const MEMORY_ARCHITECTURE: u32 = 145;
    const LAYERS_FROM_ANY_STAGE: u32 = 152;
    const ADDRESSES: u32 = 153;

    const CREATES_ANYWHERE: u32 = 1;
    const HAS_DOUBLES: u32 = 0x1;
    const HAS_COMPUTE: u32 = 0x2;
    const READS_UNORDERED: u32 = 0x20;
    const HAS_ORDERED_VIEWS: u32 = 0x40;
    const YES: u32 = 1;
    const ADDRESS_BITS: u32 = 40;
    const KEEPS_DEBUG_BINARIES: u32 = 1;
    const LEVELS: u32 = 0b1111;

    let Ok(asked) = request.read() else {
        return result::INVALID_ARGUMENT;
    };
    let to = User::<u32>::new(asked.data.0);
    let Some(Device { abilities, .. }) = Device::current() else {
        return result::FAILED;
    };
    let shader = flags_of([
        (true, HAS_COMPUTE),
        (abilities.has_doubles, HAS_DOUBLES),
        (abilities.reads_without_format, READS_UNORDERED),
        (abilities.has_ordered_views, HAS_ORDERED_VIEWS),
    ]);
    let has_logic = abilities.has_logic_operations.into();
    let raster = abilities.conservative_tier();
    let answer: &[u32] = match asked.kind {
        THREADING => &[CREATES_ANYWHERE],
        SHADER => &[shader],
        PIPELINE => &[LEVELS],
        OPTIONS => &[has_logic, KEEPS_DEBUG_BINARIES],
        ARCHITECTURE => &[0],
        MIN_PRECISION | MEMORY_ARCHITECTURE => &[0, 0],
        TILES => &[0],
        CONSERVATIVE_RASTER => &[raster],
        LAYERS_FROM_ANY_STAGE => &[YES],
        ADDRESSES => &[ADDRESS_BITS],
        kind => {
            tracing::debug!(kind, "unknown capability");
            return result::INVALID_ARGUMENT;
        }
    };
    let len = (asked.len as usize / 4).min(answer.len());
    match to.write_all(&answer[..len]) {
        Ok(()) => result::OK,
        Err(_) => result::INVALID_ARGUMENT,
    }
}
