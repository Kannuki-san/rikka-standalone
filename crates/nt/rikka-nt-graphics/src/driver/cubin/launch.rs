use std::collections::BTreeMap;
use std::sync::Arc;

use ash::vk::{self, Handle as _};
use rikka_sync::Mutex;

use super::kernel::{Loaded, loaded};
use super::object::Object;
use super::{Failure, cuda};
use crate::driver::immediate::bound::Dirty;
use crate::driver::immediate::context::{Context, Garbage};
use crate::gpu::cuda::{Cuda, Start};
use crate::gpu::{Device, Error};

/// The runtime an object belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    Direct3d11,
    Direct3d12,
}

#[derive(Debug)]
enum Kernel {
    Function {
        raw: vk::CuFunctionNVX,
        block: [u32; 3],
        shared_len: u32,
    },
    Shader(Arc<Loaded>),
}

/// A kernel to be started, with its arguments.
#[derive(Debug)]
pub struct Launch {
    kernel: Kernel,
    grid: [u32; 3],
    arguments: Vec<u8>,
}

impl Launch {
    /// Starts what [`create_shader`](super::create_shader) returned.
    pub fn of_shader(shader: u64, grid: [u32; 3], arguments: Vec<u8>) -> Result<Self, Failure> {
        Ok(Self {
            kernel: Kernel::Shader(loaded(shader)?),
            grid,
            arguments,
        })
    }

    /// Starts what [`create_function`](super::create_function) returned.
    #[must_use]
    pub fn of_function(
        function: u64,
        grid: [u32; 3],
        block: [u32; 3],
        shared_len: u32,
        arguments: Vec<u8>,
    ) -> Self {
        Self {
            kernel: Kernel::Function {
                raw: vk::CuFunctionNVX::from_raw(function),
                block,
                shared_len,
            },
            grid,
            arguments,
        }
    }

    fn start(&self) -> Start<'_> {
        let (function, block, shared_len) = match &self.kernel {
            Kernel::Function {
                raw,
                block,
                shared_len,
            } => (*raw, *block, *shared_len),
            Kernel::Shader(shader) => (shader.function, shader.block, shader.shared_len),
        };
        Start {
            function,
            grid: self.grid,
            block,
            shared_len,
            arguments: &self.arguments,
        }
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Launches(Vec<Launch>);

impl Launches {
    pub(in crate::driver) fn record(&self, device: &Device, commands: vk::CommandBuffer) {
        let Some(cuda) = Cuda::current() else {
            return;
        };
        for (index, launch) in self.0.iter().enumerate() {
            if index > 0 {
                follow(device, commands);
            }
            cuda.start(commands, &launch.start());
        }
    }
}

fn follow(device: &Device, commands: vk::CommandBuffer) {
    let barriers = [vk::MemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)];
    let dependency = vk::DependencyInfo::default().memory_barriers(&barriers);
    unsafe { device.raw.cmd_pipeline_barrier2(commands, &dependency) };
}

#[derive(Debug)]
struct Waiting {
    launches: BTreeMap<u32, Launches>,
    next: u32,
}

static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    launches: BTreeMap::new(),
    next: 1,
});

impl Waiting {
    fn add(&mut self, launches: Launches) -> u32 {
        const MOST: usize = 0x1000;
        while self.launches.len() >= MOST {
            self.launches.pop_first();
        }
        let number = self.next;
        self.next = self.next.checked_add(1).unwrap_or(1);
        self.launches.insert(number, launches);
        number
    }
}

const HALF: u32 = 16;

/// Starts kernels where a context or a command list is right now.
pub fn launch(runtime: Runtime, context: u64, launches: Vec<Launch>) -> Result<(), Failure> {
    const LOW: u32 = (1 << HALF) - 1;
    let dispatch = match runtime {
        Runtime::Direct3d11 => 41,
        Runtime::Direct3d12 => 14,
    };
    cuda()?;
    let context = Object::new(context)?;
    let number = WAITING.lock().add(Launches(launches));
    let [height, depth] = [number & LOW, number >> HALF];
    context.call(dispatch, &[0, height.into(), depth.into()])?;
    Ok(())
}

pub(in crate::driver) fn take(height: u32, depth: u32) -> Option<Launches> {
    if height >> HALF != 0 || depth >> HALF != 0 {
        return None;
    }
    let number = depth << HALF | height;
    WAITING.lock().launches.remove(&number)
}

pub(in crate::driver) fn launch_in(context: &mut Context, launches: Launches) -> Result<(), Error> {
    context.plain_commands()?;
    context.show_everything()?;
    let commands = context.commands()?;
    launches.record(context.device, commands);
    context.show_everything()?;
    context.dirty |= Dirty::ALL_SETS
        .and(Dirty::SHADERS)
        .and(Dirty::DESCRIPTOR_BUFFER);
    context.draw_count += launches.0.len() as u32;
    context.discard(Garbage::Launches(Box::new(launches)));
    Ok(())
}
