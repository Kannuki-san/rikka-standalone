use std::sync::OnceLock;

use ash::{khr, vk};
use rikka_spirv::Shader;

use super::{Device, Error, Numbers, words};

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
    pub(crate) from: vk::ImageView,
    pub(crate) samples: vk::SampleCountFlags,
    pub(crate) corner: vk::Offset2D,
    pub(crate) to: vk::ImageView,
    pub(crate) area: vk::Rect2D,
    pub(crate) written: Written,
    pub(crate) way: Way,
}

const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;
const PUSH_LEN: u32 = 16;

struct Pipelines {
    layout: vk::PipelineLayout,
    pushing: khr::push_descriptor::Device,
    made: rikka_sync::Mutex<Vec<(Written, vk::Pipeline)>>,
}

#[derive(Default)]
pub(crate) struct Resolving(OnceLock<Option<Pipelines>>);

impl Pipelines {
    fn new(device: &Device) -> Result<Self, Error> {
        let raw = &device.raw;
        let bindings = [vk::DescriptorSetLayoutBinding::default()
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let information = vk::DescriptorSetLayoutCreateInfo::default()
            .flags(vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR)
            .bindings(&bindings);
        let sets = [unsafe { raw.create_descriptor_set_layout(&information, None)? }];
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)
            .size(PUSH_LEN)];
        let information = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&sets)
            .push_constant_ranges(&ranges);
        Ok(Self {
            layout: unsafe { raw.create_pipeline_layout(&information, None)? },
            pushing: khr::push_descriptor::Device::new(&device.gpu.instance, raw),
            made: rikka_sync::Mutex::default(),
        })
    }

    fn pipeline(&self, device: &Device, written: Written) -> Result<vk::Pipeline, Error> {
        let mut made = self.made.lock();
        if let Some((_, known)) = made.iter().find(|(of, _)| *of == written) {
            return Ok(*known);
        }
        let pipeline = pipeline(device, self.layout, written)?;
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

fn pipeline(
    device: &Device,
    layout: vk::PipelineLayout,
    written: Written,
) -> Result<vk::Pipeline, Error> {
    let raw = &device.raw;
    let vertex = device.module(&words(nt_kernels::RESOLVE_REAL_VERT.spirv))?;
    let fragment = device.module(&words(shader_of(written).spirv));
    let fragment = fragment.inspect_err(|_| unsafe { raw.destroy_shader_module(vertex, None) })?;
    let stages = [
        (vk::ShaderStageFlags::VERTEX, vertex),
        (vk::ShaderStageFlags::FRAGMENT, fragment),
    ]
    .map(|(stage, module)| {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(module)
            .name(c"main")
    });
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
    let vertices = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
    let samples = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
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
    let blend = match written {
        Written::Color(_) => vk::PipelineColorBlendStateCreateInfo::default().attachments(&plain),
        _ => vk::PipelineColorBlendStateCreateInfo::default(),
    };
    let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
    let information = [vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertices)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering)];
    let cache = vk::PipelineCache::null();
    let made = unsafe { raw.create_graphics_pipelines(cache, &information, None) };
    for stage in &stages {
        unsafe { raw.destroy_shader_module(stage.module, None) };
    }
    Ok(made.map_err(|(_, error)| error)?[0])
}

impl Device {
    pub(crate) fn resolve(
        &'static self,
        commands: vk::CommandBuffer,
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
        let push = [across, down, asked.samples.as_raw(), asked.way as u32];
        let push: Vec<u8> = push.iter().flat_map(|word| word.to_le_bytes()).collect();
        let images = [vk::DescriptorImageInfo::default()
            .image_view(asked.from)
            .image_layout(GENERAL)];
        let writes = [vk::WriteDescriptorSet::default()
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&images)];
        let point = vk::PipelineBindPoint::GRAPHICS;
        let layout = pipelines.layout;
        unsafe {
            raw.cmd_begin_rendering(commands, &rendering);
            raw.cmd_bind_pipeline(commands, point, pipeline);
            raw.cmd_set_viewport(commands, 0, &[viewport]);
            raw.cmd_set_scissor(commands, 0, &[asked.area]);
            pipelines
                .pushing
                .cmd_push_descriptor_set(commands, point, layout, 0, &writes);
            raw.cmd_push_constants(commands, layout, vk::ShaderStageFlags::FRAGMENT, 0, &push);
            raw.cmd_draw(commands, 3, 1, 0, 0);
            raw.cmd_end_rendering(commands);
        }
        Ok(())
    }
}
