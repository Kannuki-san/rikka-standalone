use std::sync::OnceLock;

use rikka_spirv::Shader;
use rikka_vulkan::vk;

use super::{Device, Error, HeapRoom, Mappings, Numbers, ScreenPipeline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Average,
    Least,
    Most,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Written {
    Color(vk::Format),
    Depth(vk::Format),
    Stencil(vk::Format),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Resolve {
    pub(crate) from: vk::ImageViewCreateInfo<'static>,
    pub(crate) samples: vk::SampleCountFlags,
    pub(crate) corner: vk::Offset2D,
    pub(crate) to: vk::ImageView,
    pub(crate) area: vk::Rect2D,
    pub(crate) written: Written,
    pub(crate) way: Way,
}

const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;
const OPTIONS: usize = 4;

struct Pipelines {
    mappings: Mappings,
    made: rikka_sync::Mutex<Vec<(Written, vk::Pipeline)>>,
}

#[derive(Default)]
pub(crate) struct Resolving(OnceLock<Option<Pipelines>>);

impl Pipelines {
    fn new(device: &Device) -> Result<Self, Error> {
        let push_at = OPTIONS * size_of::<u32>();
        Ok(Self {
            mappings: device.heaps.image_mappings(&[], 0, push_at)?,
            made: rikka_sync::Mutex::default(),
        })
    }

    fn pipeline(&self, device: &Device, written: Written) -> Result<vk::Pipeline, Error> {
        let mut made = self.made.lock();
        if let Some((_, known)) = made.iter().find(|(of, _)| *of == written) {
            return Ok(*known);
        }
        let pipeline = pipeline(device, &self.mappings, written)?;
        made.push((written, pipeline));
        Ok(pipeline)
    }
}

fn shader_of(written: Written) -> &'static Shader {
    match written {
        Written::Color(format) => match Numbers::of(format) {
            Numbers::Real => &nt_kernels::RESOLVE_REAL_FRAG,
            Numbers::Signed => &nt_kernels::RESOLVE_SIGNED_FRAG,
            Numbers::Unsigned => &nt_kernels::RESOLVE_UNSIGNED_FRAG,
        },
        Written::Depth(_) => &nt_kernels::RESOLVE_DEPTH_FRAG,
        Written::Stencil(_) => &nt_kernels::RESOLVE_STENCIL_FRAG,
    }
}

fn pipeline(device: &Device, mappings: &Mappings, written: Written) -> Result<vk::Pipeline, Error> {
    let mut rendering = vk::PipelineRenderingCreateInfo::default();
    let colors;
    match written {
        Written::Color(format) => {
            colors = [format];
            rendering = rendering.color_attachment_formats(&colors);
        }
        Written::Depth(format) => rendering = rendering.depth_attachment_format(format),
        Written::Stencil(format) => rendering = rendering.stencil_attachment_format(format),
    }
    let replaces = vk::StencilOpState {
        fail_op: vk::StencilOp::REPLACE,
        pass_op: vk::StencilOp::REPLACE,
        depth_fail_op: vk::StencilOp::REPLACE,
        compare_op: vk::CompareOp::ALWAYS,
        compare_mask: u32::MAX,
        write_mask: u32::MAX,
        reference: 0,
    };
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(matches!(written, Written::Depth(_)))
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::ALWAYS)
        .stencil_test_enable(matches!(written, Written::Stencil(_)))
        .front(replaces)
        .back(replaces);
    let plain = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let asked = ScreenPipeline {
        shaders: [&nt_kernels::RESOLVE_REAL_VERT, shader_of(written)],
        topology: vk::PrimitiveTopology::TRIANGLE_LIST,
        blending: match written {
            Written::Color(_) => &plain,
            _ => &[],
        },
        depth,
        rendering,
    };
    device.screen_pipeline(&asked, mappings)
}

impl Device {
    pub(crate) fn resolve(
        &'static self,
        commands: vk::CommandBuffer,
        room: &HeapRoom,
        asked: &Resolve,
    ) -> Result<(), Error> {
        let pipelines = self.resolving.0.get_or_init(|| {
            Pipelines::new(self)
                .inspect_err(|error| tracing::error!("failed to prepare resolving: {error}"))
                .ok()
        });
        let pipelines = pipelines.as_ref().ok_or(Error::NoGpu)?;
        let pipeline = pipelines.pipeline(self, asked.written)?;
        let raw = &self.raw;
        let attachment = vk::RenderingAttachmentInfo::default()
            .image_view(asked.to)
            .image_layout(GENERAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE);
        let attachments = [attachment];
        let rendering = vk::RenderingInfo::default()
            .render_area(asked.area)
            .layer_count(1);
        let rendering = match asked.written {
            Written::Color(_) => rendering.color_attachments(&attachments),
            Written::Depth(_) => rendering.depth_attachment(&attachment),
            Written::Stencil(_) => rendering.stencil_attachment(&attachment),
        };
        let (offset, extent) = (asked.area.offset, asked.area.extent);
        let viewport = vk::Viewport {
            x: offset.x as f32,
            y: offset.y as f32,
            width: extent.width as f32,
            height: extent.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let shift = [asked.corner.x - offset.x, asked.corner.y - offset.y];
        let [across, down] = shift.map(i32::cast_unsigned);
        let first = self.heaps.show(self, commands, room, &[asked.from]);
        let options: [u32; OPTIONS] = [across, down, asked.samples.as_raw(), asked.way as u32];
        self.heaps.push(commands, 0, &options);
        self.heaps.push(commands, OPTIONS, &[first]);
        let point = vk::PipelineBindPoint::GRAPHICS;
        unsafe {
            raw.cmd_begin_rendering(commands, &rendering);
            raw.cmd_bind_pipeline(commands, point, pipeline);
            raw.cmd_set_viewport(commands, 0, &[viewport]);
            raw.cmd_set_scissor(commands, 0, &[asked.area]);
            raw.cmd_draw(commands, 3, 1, 0, 0);
            raw.cmd_end_rendering(commands);
        }
        Ok(())
    }
}
