use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;

use super::queue::flag;
use super::{device, feedback, table};
use crate::driver::{function_table, result};
use crate::gpu::{Abilities, Device};
use crate::kmt::structures;

const VERSION: u64 = 0x000c_0050_006e_0000;

structures! {
    OpenAdapter {
        runtime_adapter: u64,
        adapter: u64,
        callbacks: u64,
        functions: u64,
    }
    GetCapabilities {
        kind: u32,
        padding: u32,
        information: u64,
        data: u64,
        len: u32,
        end: u32,
    }
}

static LIST_TABLE: AtomicU64 = AtomicU64::new(0);
static DECODE_LIST_TABLE: AtomicU64 = AtomicU64::new(0);
static PROCESS_LIST_TABLE: AtomicU64 = AtomicU64::new(0);

pub(super) fn list_table(queue_flags: u32) -> u64 {
    let table = if queue_flags & flag::DECODES != 0 {
        &DECODE_LIST_TABLE
    } else if queue_flags & flag::PROCESSES != 0 {
        &PROCESS_LIST_TABLE
    } else {
        &LIST_TABLE
    };
    table.load(Ordering::Relaxed)
}

pub(in crate::driver) fn open(request: User<OpenAdapter>) -> u32 {
    const ADAPTER: u64 = 1;
    let done = || {
        let mut asked = request.read()?;
        asked.adapter = ADAPTER;
        User::new(asked.functions).write_all(functions()?)?;
        request.write(asked)
    };
    result::of(done())
}

fn functions() -> Result<&'static [u64], NtStatus> {
    table::made_once!(function_table! {
        CalcPrivateDeviceSize => device::size,
        CreateDevice => device::create,
        CloseAdapter => close,
        GetSupportedVersions => supported_versions,
        GetCaps => capabilities,
        GetOptionalDDITables => optional_tables,
        FillDDITable => fill_table,
        DestroyDevice => device::destroy,
    })
}

fn close(_adapter: u64) -> u32 {
    result::OK
}

fn supported_versions(_adapter: u64, count: User<u32>, to: User<u64>) -> u32 {
    let done = || {
        if let Some(to) = to.given() {
            to.write(VERSION)?;
        }
        count.write(1)
    };
    result::of(done())
}

fn optional_tables(_adapter: u64, count: User<u32>, _to: u64) -> u32 {
    result::of(count.write(0))
}

fn fill_table(_adapter: u64, kind: u32, to: User<u64>, len: u64, index: u32, runtime: u64) -> u32 {
    const DEVICE: u32 = 0;
    const LIST: u32 = 1;
    const QUEUE: u32 = 2;
    const DXGI: u32 = 3;
    const DEVICE_VIDEO: u32 = 4;
    const DECODE_QUEUE: u32 = 11;
    const DECODE_LIST: u32 = 12;
    const PROCESS_QUEUE: u32 = 13;
    const PROCESS_LIST: u32 = 14;
    const ENCODE_LIST: u32 = 21;
    const ENCODE_QUEUE: u32 = 22;
    const FEATURES: u32 = 27;
    tracing::debug!(kind, len, index, "table");
    let named = match kind {
        LIST => Some(&LIST_TABLE),
        DECODE_LIST => Some(&DECODE_LIST_TABLE),
        PROCESS_LIST => Some(&PROCESS_LIST_TABLE),
        _ => None,
    };
    if let Some(named) = named.filter(|_| index == 0) {
        named.store(runtime, Ordering::Relaxed);
    }
    let done = || {
        let functions = match kind {
            DEVICE => table::device_functions()?,
            LIST => table::list_functions()?,
            QUEUE => table::queue_functions()?,
            DXGI => table::dxgi_functions()?,
            DEVICE_VIDEO => table::video_functions()?,
            DECODE_QUEUE | PROCESS_QUEUE | ENCODE_QUEUE => table::video_queue_functions()?,
            DECODE_LIST => table::decode_list_functions()?,
            PROCESS_LIST => table::process_list_functions()?,
            ENCODE_LIST => table::encode_list_functions()?,
            FEATURES => table::feature_functions()?,
            _ => return Err(NtStatus::NOT_SUPPORTED),
        };
        let count = functions.len().min(len as usize / size_of::<u64>());
        to.write_all(&functions[..count])
    };
    result::of(done())
}

mod question {
    pub(super) const MEMORY_ARCHITECTURE: u32 = 1002;
    pub(super) const LAYOUT_SETS: u32 = 1003;
    pub(super) const SHADER: u32 = 1004;
    pub(super) const ARCHITECTURE: u32 = 1005;
    pub(super) const OPTIONS: u32 = 1006;
    pub(super) const PIPELINE: u32 = 1007;
    pub(super) const ADDRESSES: u32 = 1009;
    pub(super) const SHADER_MODELS: u32 = 1012;
    pub(super) const FEEDBACK_MAP: u32 = 1070;
    pub(super) const PIPELINE_1: u32 = 1074;
    pub(super) const PARALLEL_LISTS: u32 = 1069;
    pub(super) const GEOMETRY_FREEDOM: u32 = 1078;
    pub(super) const HEAP_SIZES: u32 = 1082;
    pub(super) const INDIRECT_TIER: u32 = 1088;
    pub(super) const SHADER_MODEL_6_8: u32 = 1091;
}

fn feature_level() -> u32 {
    const LEVEL_11_1: u32 = 11;
    const LEVEL_12_0: u32 = 12;
    const LEVEL_12_1: u32 = 13;
    const LEVEL_12_2: u32 = 14;
    let Some(device) = Device::current() else {
        return LEVEL_11_1;
    };
    let abilities = &device.abilities;
    let has_tiles = abilities.has_sparse_images && abilities.has_waves;
    let has_order = abilities.has_ordered_views && abilities.has_conservative_raster;
    let has_ultimate = abilities.has_rays && abilities.has_meshes && abilities.has_shading_rates;
    match (has_tiles, has_order) {
        (true, true) if has_ultimate => LEVEL_12_2,
        (true, true) => LEVEL_12_1,
        (true, false) => LEVEL_12_0,
        _ => LEVEL_11_1,
    }
}
const SHADER_MODELS: [u32; 10] = [
    0x0005_0015,
    0x0006_0005,
    0x0006_0015,
    0x0006_0025,
    0x0006_0035,
    0x0006_0045,
    0x0006_0055,
    0x0006_0065,
    0x0006_0075,
    0x0006_0085,
];

fn known_models() -> &'static [u32] {
    let has_all = Device::current().is_some_and(|device| {
        let abilities = &device.abilities;
        abilities.has_waves && abilities.has_long_numbers && abilities.has_compute_derivatives
    });
    if has_all {
        &SHADER_MODELS
    } else {
        &SHADER_MODELS[..1]
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Options {
    binding: u32,
    conservative_raster: u32,
    tiled_resources: u32,
    shares_across_nodes: u32,
    has_layer_from_any_stage: u32,
    has_logic_operations: u32,
    heaps: u32,
    has_depth_bounds: u32,
    sample_positions: u32,
    has_copy_timestamps: u32,
    immediate_write_queues: u32,
    view_instancing: u32,
    has_barycentrics: u32,
    has_small_multisampled: u32,
    is_undefined_layout_fixed: u32,
    has_tiled_volumes_to_read: u32,
    render_passes: u32,
    ray_tracing: u32,
    shading_rates: u32,
    has_primitive_rates_with_viewports: u32,
    has_more_shading_rates: u32,
    rate_tile: u32,
    has_background_work: u32,
    mesh_shaders: u32,
    sampler_feedback: u32,
    has_shader_cache: u32,
    has_all_layers_from_meshes: u32,
    has_sum_of_rates: u32,
    has_rates_from_meshes: u32,
    counts_culled_mesh_primitives: u32,
    has_enhanced_barriers: u32,
}

unsafe impl rikka_nt_abi::Plain for Options {}

impl Options {
    fn new(abilities: &Abilities) -> Self {
        const YES: u32 = 1;
        const TIER_1: u32 = 1;
        const TIER_2: u32 = 2;
        const TIER_3: u32 = 3;
        const ALL_QUEUES: u32 = 7;
        const RAY_TIER_1_1: u32 = 11;
        const MESH_TIER_1: u32 = 10;
        const FEEDBACK_TIER_0_9: u32 = 90;
        Self {
            binding: TIER_3,
            conservative_raster: match (
                abilities.has_conservative_raster,
                abilities.has_full_coverage,
            ) {
                (true, true) => TIER_3,
                (true, false) => TIER_1,
                _ => 0,
            },
            tiled_resources: match (abilities.has_sparse_images, abilities.has_sparse_volumes) {
                (true, true) => TIER_3,
                (true, false) => TIER_2,
                _ => 0,
            },
            has_layer_from_any_stage: YES,
            has_logic_operations: YES,
            heaps: TIER_2,
            has_depth_bounds: YES,
            sample_positions: abilities.sample_grid,
            has_copy_timestamps: YES,
            immediate_write_queues: ALL_QUEUES,
            shading_rates: if abilities.has_shading_rates {
                TIER_2
            } else {
                0
            },
            has_primitive_rates_with_viewports: abilities.has_rates_with_viewports.into(),
            has_more_shading_rates: abilities.has_coarse_rates.into(),
            rate_tile: if abilities.has_shading_rates {
                abilities.rate_tile
            } else {
                0
            },
            has_sum_of_rates: abilities.has_product_of_rates.into(),
            mesh_shaders: if abilities.has_meshes { MESH_TIER_1 } else { 0 },
            has_all_layers_from_meshes: abilities.has_meshes.into(),
            sampler_feedback: FEEDBACK_TIER_0_9,
            has_rates_from_meshes: abilities.has_rates_from_meshes.into(),
            ray_tracing: if abilities.has_rays { RAY_TIER_1_1 } else { 0 },
            has_barycentrics: abilities.has_barycentrics.into(),
            has_enhanced_barriers: YES,
            ..Self::default()
        }
    }
}

fn shader_abilities() -> Vec<u32> {
    const YES: u32 = 1;
    const LANES_AT_ONCE: u32 = 3072;
    const IN_16_BITS: u32 = 2;
    let Some(device) = Device::current() else {
        return vec![0; 16];
    };
    let abilities = &device.abilities;
    let [least, most] = abilities.lanes;
    vec![
        if abilities.has_short_numbers {
            IN_16_BITS
        } else {
            0
        },
        YES,
        abilities.has_stencil_output.into(),
        YES,
        abilities.has_ordered_views.into(),
        abilities.has_waves.into(),
        least,
        most,
        LANES_AT_ONCE,
        abilities.has_long_numbers.into(),
        abilities.has_short_numbers.into(),
        abilities.has_image_long_atomics.into(),
        abilities.has_shared_long_atomics.into(),
        0,
        0,
        abilities.has_long_atomics.into(),
    ]
}

fn capabilities(_adapter: u64, request: User<GetCapabilities>) -> u32 {
    const ADDRESS_BITS: u32 = 40;
    const ROWS: [u32; 2] = [512 << 16 | 16, 1 << 16 | 256];
    const FLEXIBLE_SLICES: u32 = 1;
    const INDIRECT_TIER_1: u32 = 10;
    const IS_COHERENT: u32 = 1;
    const YES: u32 = 1;
    const HEAP_SIZES: [u32; 4] = [0x1f, 4000, 2048, 1_000_000];
    let Ok(asked) = request.read() else {
        return result::INVALID_ARGUMENT;
    };
    let to = User::<u32>::new(asked.data);
    let answer: Vec<u32> = match asked.kind {
        question::MEMORY_ARCHITECTURE => vec![0, IS_COHERENT, 0, 0, 0],
        question::LAYOUT_SETS => vec![ROWS[0], ROWS[1], ROWS[0], ROWS[1], FLEXIBLE_SLICES],
        question::SHADER => shader_abilities(),
        question::ARCHITECTURE => vec![0],
        question::OPTIONS => return options(to.cast()),
        question::PIPELINE => vec![feature_level()],
        question::ADDRESSES => vec![ADDRESS_BITS],
        question::SHADER_MODELS => return shader_models(to.cast()),
        question::FEEDBACK_MAP => return result::of(feedback::tell_size(asked.data)),
        question::PIPELINE_1 => vec![to.read().unwrap_or_default(), feature_level()],
        question::PARALLEL_LISTS => vec![0],
        question::GEOMETRY_FREEDOM => vec![0, 0, YES, YES],
        question::HEAP_SIZES => HEAP_SIZES.to_vec(),
        question::INDIRECT_TIER => vec![INDIRECT_TIER_1],
        question::SHADER_MODEL_6_8 => vec![YES, YES],
        kind => {
            tracing::debug!(kind, len = asked.len, "unknown capability");
            vec![0; asked.len as usize / size_of::<u32>()]
        }
    };
    let len = (asked.len as usize / size_of::<u32>()).min(answer.len());
    result::of(to.write_all(&answer[..len]))
}

fn options(to: User<Options>) -> u32 {
    let options = Device::current().map(|device| Options::new(&device.abilities));
    result::of(to.write(options.unwrap_or_default()))
}

fn shader_models(request: User<[u64; 2]>) -> u32 {
    let done = || {
        let [count, list] = request.read()?;
        let count = User::<u32>::new(count);
        if let Some(list) = User::<u32>::new(list).given() {
            let room = (count.read()? as usize).min(known_models().len());
            list.write_all(&known_models()[..room])?;
        }
        count.write(known_models().len() as u32)
    };
    result::of(done())
}
