mod adapter;
pub mod cubin;
mod d3d11;
mod d3d12;
mod d3d9;
mod fields;
mod immediate;

mod library;
mod shared_picture;
mod sharing;
mod signature;
mod slot;
mod solo;
mod state;

use rikka_nt_shader::Stage;
use rikka_vulkan::vk;

pub(crate) use d3d12::show as show_known;
pub(crate) use immediate::window::{show_presented, update_presented};
pub use library::driver_libraries;
pub(crate) use rikka_nt_kernel::function_table;
pub(crate) use shared_picture::SharedPicture;
pub(crate) use sharing::Description;

pub(crate) mod result {
    use rikka_vulkan::vk;

    use crate::gpu::Error;

    pub(crate) const OK: u32 = 0;
    pub(crate) const FAILED: u32 = 0x8000_4005;
    pub(crate) const INVALID_ARGUMENT: u32 = 0x8007_0057;
    pub(crate) const NOT_IMPLEMENTED: u32 = 0x8000_4001;

    pub(crate) fn number(error: &Error) -> u32 {
        const OUT_OF_MEMORY: u32 = 0x8007_000e;
        const DEVICE_REMOVED: u32 = 0x8876_0870;
        match error {
            Error::Memory(_) | Error::Call(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY) => OUT_OF_MEMORY,
            Error::Call(vk::Result::ERROR_DEVICE_LOST) => DEVICE_REMOVED,
            _ => FAILED,
        }
    }

    pub(crate) fn made(done: Result<(), Error>) -> u32 {
        done.map_or_else(
            |error| {
                tracing::error!("driver call failed: {error}");
                number(&error)
            },
            |()| OK,
        )
    }

    pub(crate) fn of(done: Result<(), rikka_nt_abi::NtStatus>) -> u32 {
        done.map_or_else(
            |status| {
                tracing::error!(%status, "driver call failed");
                FAILED
            },
            |()| OK,
        )
    }
}

pub(crate) fn stage_flags(stage: Stage) -> vk::ShaderStageFlags {
    match stage {
        Stage::Vertex => vk::ShaderStageFlags::VERTEX,
        Stage::Hull => vk::ShaderStageFlags::TESSELLATION_CONTROL,
        Stage::Domain => vk::ShaderStageFlags::TESSELLATION_EVALUATION,
        Stage::Geometry => vk::ShaderStageFlags::GEOMETRY,
        Stage::Pixel => vk::ShaderStageFlags::FRAGMENT,
        Stage::Compute => vk::ShaderStageFlags::COMPUTE,
        Stage::RayGeneration => vk::ShaderStageFlags::RAYGEN_KHR,
        Stage::Miss => vk::ShaderStageFlags::MISS_KHR,
        Stage::ClosestHit => vk::ShaderStageFlags::CLOSEST_HIT_KHR,
        Stage::AnyHit => vk::ShaderStageFlags::ANY_HIT_KHR,
        Stage::Intersection => vk::ShaderStageFlags::INTERSECTION_KHR,
        Stage::Callable => vk::ShaderStageFlags::CALLABLE_KHR,
        Stage::Amplification => vk::ShaderStageFlags::TASK_EXT,
        Stage::Mesh => vk::ShaderStageFlags::MESH_EXT,
    }
}

pub(crate) fn area_of([left, top, right, bottom]: [i32; 4]) -> vk::Rect2D {
    let (left, top) = (left.max(0), top.max(0));
    vk::Rect2D {
        offset: vk::Offset2D { x: left, y: top },
        extent: vk::Extent2D {
            width: (right - left).max(0) as u32,
            height: (bottom - top).max(0) as u32,
        },
    }
}

pub(crate) fn viewport_of([x, y, width, height, min_depth, max_depth]: [f32; 6]) -> vk::Viewport {
    vk::Viewport {
        x,
        y: y + height,
        width: width.max(1.0),
        height: -height.max(1.0),
        min_depth,
        max_depth,
    }
}

pub(crate) fn dump_shader(code: &[u32], spirv: &[u32], stage: rikka_nt_shader::Stage) {
    const FOLDER_VARIABLE: &str = "RIKKA_NT_SHADERS";
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let Some(folder) = std::env::var_os(FOLDER_VARIABLE).map(std::path::PathBuf::from) else {
        return;
    };
    let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let bytes =
        |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|word| word.to_le_bytes()).collect() };
    for (kind, words) in [("dxbc", code), ("spv", spirv)] {
        let path = folder.join(format!("{number:04}-{stage:?}.{kind}"));
        if let Err(error) = std::fs::write(&path, bytes(words)) {
            tracing::warn!("failed to write {}: {error}", path.display());
        }
    }
}
