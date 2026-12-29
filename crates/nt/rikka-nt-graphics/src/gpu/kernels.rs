use std::sync::OnceLock;

use rikka_spirv::Shader;
use rikka_vulkan::vk;

use super::{Device, Mappings, halves, words};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rows {
    pub(crate) address: u64,
    pub(crate) row_len: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FeedbackWay {
    Finest,
    Level(u32),
    FromFinest,
    FromLevel(u32),
}

#[derive(Debug, Default)]
pub(crate) struct Kernels {
    any_samples: OnceLock<Option<vk::Pipeline>>,
    counted_rays: OnceLock<Option<vk::Pipeline>>,
    depth_rows: OnceLock<Option<vk::Pipeline>>,
    feedback: OnceLock<Option<vk::Pipeline>>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DepthWay {
    ToReal = 0,
    FromReal = 1,
}

fn dispatch(
    device: &Device,
    commands: vk::CommandBuffer,
    kernel: &'static OnceLock<Option<vk::Pipeline>>,
    shader: &Shader,
    push: &[u32],
    groups: [u32; 2],
) {
    let kernel = kernel.get_or_init(|| {
        { device.compute_pipeline(&words(shader), &Mappings::default(), None) }
            .inspect_err(|error| tracing::error!("failed to make kernel: {error}"))
            .ok()
    });
    let Some(kernel) = kernel else {
        return;
    };
    let raw = &device.raw;
    device.heaps.push(commands, 0, push);
    let [across, down] = groups;
    unsafe {
        raw.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, *kernel);
        raw.cmd_dispatch(commands, across, down, 1);
    }
}

impl Device {
    fn turn_rows(
        &'static self,
        commands: vk::CommandBuffer,
        (kernel, shader): (&'static OnceLock<Option<vk::Pipeline>>, &Shader),
        [from, to]: [Rows; 2],
        [width, height]: [u32; 2],
        way: &[u32],
    ) {
        const TEXELS_OF_GROUP: [u32; 2] = [32, 8];
        let addresses = [from.address, to.address].map(halves).concat();
        let sizes = [width, height, from.row_len, to.row_len];
        dispatch(
            self,
            commands,
            kernel,
            shader,
            &[&addresses[..], &sizes, way].concat(),
            [
                width.div_ceil(TEXELS_OF_GROUP[0]),
                height.div_ceil(TEXELS_OF_GROUP[1]),
            ],
        );
    }

    pub(crate) fn turn_feedback(
        &'static self,
        commands: vk::CommandBuffer,
        rows: [Rows; 2],
        size: [u32; 2],
        way: FeedbackWay,
    ) {
        let (way, level) = match way {
            FeedbackWay::Finest => (0, 0),
            FeedbackWay::Level(level) => (1, level),
            FeedbackWay::FromFinest => (2, 0),
            FeedbackWay::FromLevel(level) => (3, level),
        };
        let kernel = (&self.kernels.feedback, &nt_kernels::FEEDBACK_COMP);
        self.turn_rows(commands, kernel, rows, size, &[way, level]);
    }

    pub(super) fn turn_depth(
        &'static self,
        commands: vk::CommandBuffer,
        rows: [Rows; 2],
        size: [u32; 2],
        way: DepthWay,
    ) {
        let kernel = (&self.kernels.depth_rows, &nt_kernels::DEPTH_ROWS_COMP);
        self.turn_rows(commands, kernel, rows, size, &[way as u32]);
    }

    pub(crate) fn count_rays(
        &'static self,
        commands: vk::CommandBuffer,
        count: u64,
        arguments: (u64, u32),
        to: u64,
        most: u32,
    ) {
        const WORD_LEN: u32 = 4;
        let (from, stride) = arguments;
        let addresses = [count, from, to].map(halves).concat();
        let push = [&addresses[..], &[stride / WORD_LEN, most]].concat();
        dispatch(
            self,
            commands,
            &self.kernels.counted_rays,
            &nt_kernels::COUNTED_RAYS_COMP,
            &push,
            [most, 1],
        );
    }

    pub(crate) fn tell_any_samples(
        &'static self,
        commands: vk::CommandBuffer,
        counts: u64,
        answers: u64,
        count: u32,
    ) {
        const GROUP_LEN: u32 = 64;
        let addresses = [counts, answers].map(halves).concat();
        let push = [&addresses[..], &[count]].concat();
        dispatch(
            self,
            commands,
            &self.kernels.any_samples,
            &nt_kernels::ANY_SAMPLES_COMP,
            &push,
            [count.div_ceil(GROUP_LEN), 1],
        );
    }
}
