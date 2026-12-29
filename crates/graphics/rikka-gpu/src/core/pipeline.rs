use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Weak};

use rikka_sync::Mutex;
use rikka_vulkan::vk;

use crate::core::background::{Pool, Slot};
use crate::core::device::RenderDevice;
use crate::core::pipeline_cache::PersistentCache;
use crate::core::shader::ShaderCode;
use crate::error::{Error, Result};

pub const CANVAS_FORMATS: [vk::Format; 2] =
    [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM];

const MAX_PIPELINE_WORKERS: usize = 4;

type Build<T> = Arc<dyn Fn(&Arc<RenderDevice>) -> Result<T> + Send + Sync>;

type Watcher = Box<dyn FnOnce() + Send>;

static PIPELINES: Pool = Pool::new("rikka-pipelines", pipeline_workers);

fn pipeline_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |cores| cores.get() / 2)
        .clamp(1, MAX_PIPELINE_WORKERS)
}

struct Shared<T> {
    slot: Slot<Result<T>>,
    watchers: Mutex<Vec<Watcher>>,
}

impl<T> Shared<T> {
    fn release_watchers(&self) {
        let watchers = std::mem::take(&mut *self.watchers.lock());
        watchers.into_iter().for_each(|watcher| watcher());
    }
}

pub struct Compiling<T> {
    device: Arc<RenderDevice>,
    build: Build<T>,
    shared: Arc<Shared<T>>,
    built: Option<T>,
    failure: Option<String>,
}

impl<T: Send + 'static> Compiling<T> {
    pub fn start(
        device: &Arc<RenderDevice>,
        build: impl Fn(&Arc<RenderDevice>) -> Result<T> + Send + Sync + 'static,
    ) -> Self {
        let compiling = Self {
            device: device.clone(),
            build: Arc::new(build),
            shared: Arc::new(Shared {
                slot: Slot::queued(),
                watchers: Mutex::new(Vec::new()),
            }),
            built: None,
            failure: None,
        };
        compiling.dispatch();
        compiling
    }

    pub fn ready(&self) -> bool {
        self.built.is_some() || self.failure.is_some() || self.shared.slot.is_done()
    }

    pub fn when_ready(&self, notify: impl FnOnce() + Send + 'static) {
        if self.built.is_some() || self.failure.is_some() {
            notify();
            return;
        }
        let notify: Watcher = Box::new(notify);
        let mut waiting = Some(notify);
        self.shared
            .slot
            .unless_done(|| self.shared.watchers.lock().extend(waiting.take()));
        if let Some(notify) = waiting {
            notify();
        }
    }

    pub fn get(&mut self) -> Result<&T> {
        if let Some(failure) = &self.failure {
            return Err(Error::Driver(failure.clone().into()));
        }
        if self.built.is_none() {
            let settled = match self.shared.slot.claim() {
                Some(built) => built,
                None => (self.build)(&self.device),
            };
            self.shared.release_watchers();
            match settled {
                Ok(built) => self.built = Some(built),
                Err(error) => {
                    self.failure = Some(describe(&error));
                    return Err(error);
                }
            }
        }
        Ok(self.built.as_ref().expect("compile result is ready"))
    }

    fn dispatch(&self) {
        let shared = Arc::clone(&self.shared);
        let build = self.build.clone();
        let device = Arc::downgrade(&self.device);
        let cache = self.device.persisted_pipeline_cache();
        cache.build_queued();
        let cache = Arc::downgrade(cache);
        PIPELINES.enqueue(move || {
            let ran = shared.slot.run(|| {
                let device = device
                    .upgrade()
                    .expect("queued build keeps its device alive");
                catch_unwind(AssertUnwindSafe(|| build(&device)))
                    .unwrap_or_else(|_| Err(Error::Invalid("pipeline build panicked".to_owned())))
            });
            if ran {
                shared.release_watchers();
            }
            drop(shared);
            save(&cache, PersistentCache::build_finished);
        });
    }
}

impl<T> std::fmt::Debug for Compiling<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compiling")
            .field("built", &self.built.is_some())
            .finish_non_exhaustive()
    }
}

impl<T> Drop for Compiling<T> {
    fn drop(&mut self) {
        drop(self.shared.slot.claim());
    }
}

fn describe(error: &Error) -> String {
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(error);
    while let Some(inner) = cause {
        text.push_str(": ");
        text.push_str(&inner.to_string());
        cause = inner.source();
    }
    text
}

pub(crate) fn save_in_background(cache: &Arc<PersistentCache>) {
    let cache = Arc::downgrade(cache);
    PIPELINES.enqueue(move || save(&cache, PersistentCache::save_if_idle));
}

fn save(cache: &Weak<PersistentCache>, write: fn(&PersistentCache) -> Result<()>) {
    let Some(cache) = cache.upgrade() else {
        return;
    };
    if let Err(error) = write(&cache) {
        tracing::warn!(%error, "failed to save pipeline cache");
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Opaque,
    Premultiplied,
    Alpha,
    Additive,
    Accumulate,
    Mix,
    Multiply,
}

pub struct GraphicsPipelineDesc<'a> {
    pub vertex_spv: &'a [u8],
    pub fragment_spv: &'a [u8],
    pub color_format: vk::Format,
    pub blend: Blend,
}

pub struct Pipeline {
    device: Arc<RenderDevice>,
    pipeline: vk::Pipeline,
}

impl Pipeline {
    pub fn build(
        device: &Arc<RenderDevice>,
        name: &str,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<Self> {
        let pipeline = create_graphics_pipeline(device, desc)?;
        device.set_object_name(pipeline, name);
        Ok(Self {
            device: device.clone(),
            pipeline,
        })
    }

    pub fn handle(&self) -> vk::Pipeline {
        self.pipeline
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        unsafe { self.device.handle().destroy_pipeline(self.pipeline) };
    }
}

fn create_graphics_pipeline(
    device: &RenderDevice,
    desc: &GraphicsPipelineDesc<'_>,
) -> Result<vk::Pipeline> {
    let vertex = ShaderCode::new(desc.vertex_spv)?;
    let fragment = ShaderCode::new(desc.fragment_spv)?;
    let (mut vertex, mut fragment) = (vertex.linked(device), fragment.linked(device));
    let stages = [
        vertex.stage(vk::ShaderStageFlags::VERTEX),
        fragment.stage(vk::ShaderStageFlags::FRAGMENT),
    ];

    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);

    let blend_attachments = [blend_state(desc.blend)];
    let color_blend =
        vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);

    let dynamic_states = [
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::BLEND_CONSTANTS,
    ];
    let dynamic_count = match desc.blend {
        Blend::Mix => dynamic_states.len(),
        _ => dynamic_states.len() - 1,
    };
    let dynamic = vk::PipelineDynamicStateCreateInfo::default()
        .dynamic_states(&dynamic_states[..dynamic_count]);

    let color_formats = [desc.color_format];
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&color_formats);

    let pipeline_info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic)
        .push_next(&mut rendering);

    device.build_graphics_pipeline(&pipeline_info)
}

pub fn blend_state(blend: Blend) -> vk::PipelineColorBlendAttachmentState {
    let base = vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA);
    match blend {
        Blend::Opaque => base.blend_enable(false),
        Blend::Premultiplied => base
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .alpha_blend_op(vk::BlendOp::ADD),
        Blend::Alpha => base
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .alpha_blend_op(vk::BlendOp::ADD),
        Blend::Additive => base
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::ONE)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ZERO)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE)
            .alpha_blend_op(vk::BlendOp::ADD),
        Blend::Accumulate => base
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ONE)
            .dst_color_blend_factor(vk::BlendFactor::ONE)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE)
            .alpha_blend_op(vk::BlendOp::ADD),
        Blend::Mix => base
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ONE_MINUS_CONSTANT_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::CONSTANT_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_CONSTANT_ALPHA)
            .dst_alpha_blend_factor(vk::BlendFactor::CONSTANT_ALPHA)
            .alpha_blend_op(vk::BlendOp::ADD),
        Blend::Multiply => base
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::ZERO)
            .dst_color_blend_factor(vk::BlendFactor::SRC_COLOR)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ZERO)
            .dst_alpha_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .alpha_blend_op(vk::BlendOp::ADD),
    }
}

impl<'a> std::fmt::Debug for GraphicsPipelineDesc<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphicsPipelineDesc")
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline").finish_non_exhaustive()
    }
}
