use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use ash::vk;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_shader::{Adaptation, Compiled, Component, Interface, Stage, StreamOutput};
use smallvec::SmallVec;

use super::device::Owner;
use super::root::RootSignature;
use super::translations::{Source, translate};
use crate::driver::fields::Request;
use crate::driver::result;
use crate::driver::signature::{
    StageSignatures, TessellationSignatures, patch_interface, read_code, stage_interface,
};
use crate::driver::slot::Slot;
use crate::driver::stage_flags;
use crate::driver::state::{
    Blend, BlendRequest, InputElement, InputLayout, StencilSide, TARGETS, compare, stencil,
};
use crate::gpu::{Device, Error, Format, Numbers};
use crate::kmt::structures;

structures! {
    CreateShader {
        root: u64,
        code: u64,
        signatures: u64,
        flags: u32,
        padding: u32,
        library: u64,
        library_index: u32,
        more_padding: u32,
        hash: [u8; 16],
    }
    CreateCapture {
        shader: CreateShader,
        entries: u64,
        entry_count: u32,
        padding: u32,
        strides: u64,
        stride_count: u32,
        rasterized: u32,
    }
    StreamEntry {
        stream: u32,
        slot: u32,
        register: u32,
        mask: u32,
    }
    CreateLayout {
        elements: u64,
        count: u32,
        end: u32,
    }
    DepthRequest {
        is_tested: u32,
        is_written: u32,
        compare: u32,
        has_stencil: u32,
        has_front: u32,
        has_back: u32,
        front_masks: [u8; 4],
        front: StencilSide,
        back: StencilSide,
        padding: u32,
        library: u64,
        library_index: u32,
        more_padding: u32,
        has_bounds: u32,
        back_masks: [u8; 4],
    }
    RasterRequest {
        fill: u32,
        cull: u32,
        front_is_counter_clockwise: u32,
        bias: f32,
        bias_clamp: f32,
        bias_slope: f32,
        clips_depth: u32,
        has_scissor: u32,
        lines: u32,
        forced_samples: u32,
        conservative: u32,
    }
    CreatePipeline {
        compute: u64,
        vertex: u64,
        pixel: u64,
        domain: u64,
        hull: u64,
        geometry: u64,
        root: u64,
        blend: u64,
        sample_mask: u32,
        padding: u32,
        raster: u64,
        depth: u64,
        layout: u64,
        strip_cut: u32,
        topology: u32,
        target_count: u32,
        formats: [u32; TARGETS],
        depth_format: u32,
        samples: u32,
        sample_quality: u32,
        mask: u32,
        more_padding: u32,
        library: u64,
        library_index: u32,
        even_more_padding: u32,
        view_count: u32,
        views_padding: u32,
        views: u64,
        view_flags: u32,
        flags_padding: u32,
        mesh: u64,
        amplification: u64,
        flags: u32,
        end: u32,
    }
}

#[derive(Clone, Debug)]
struct Capture {
    streams: Vec<StreamOutput>,
    drawn: Option<u32>,
}

#[derive(Debug)]
pub(super) struct Shader {
    stage: Stage,
    code: Vec<u32>,
    interface: Interface,
    capture: Option<Capture>,
}

#[derive(Debug)]
pub(super) struct Pipeline {
    pub(super) raw: vk::Pipeline,
    pub(super) point: vk::PipelineBindPoint,
    pub(super) cuts_strips: bool,
    pub(super) has_captures: bool,
    pub(super) has_vertices: bool,
    pub(super) depth_bias: [f32; 3],
    pub(super) depth_format: Option<Format>,
    pub(super) layout: Option<vk::PipelineLayout>,
    pub(super) stack: Option<AtomicU32>,
}

fn make_shader(
    owner: Owner,
    request: User<CreateShader>,
    slot: Slot<Shader>,
    capture: Option<Capture>,
) -> u32 {
    let made = || -> Result<(), Error> {
        owner.get().ok_or(Error::NoGpu)?;
        let asked = request.read()?;
        if asked.code == 0 {
            let shader = Shader {
                stage: Stage::Geometry,
                code: Vec::new(),
                interface: Interface::default(),
                capture,
            };
            return Ok(slot.put(Some(Box::new(shader)))?);
        }
        let code = read_code(User::new(asked.code))?;
        let stage = rikka_nt_shader::stage_of(&code)?;
        let interface = match stage {
            Stage::Compute | Stage::Mesh | Stage::Amplification => Interface::default(),
            Stage::Hull | Stage::Domain => {
                patch_interface(Request::<TessellationSignatures>::new(asked.signatures))?
            }
            _ => stage_interface(Request::<StageSignatures>::new(asked.signatures))?,
        };
        let shader = Shader {
            stage,
            code,
            interface,
            capture,
        };
        Ok(slot.put(Some(Box::new(shader)))?)
    };
    result::made(made())
}

pub(super) fn create_shader(owner: Owner, request: User<CreateShader>, slot: Slot<Shader>) -> u32 {
    make_shader(owner, request, slot, None)
}

pub(super) fn create_capture(
    owner: Owner,
    request: User<CreateCapture>,
    slot: Slot<Shader>,
) -> u32 {
    const NONE: u32 = u32::MAX;
    const GAP: u32 = u32::MAX;
    let read = || {
        let asked = request.read()?;
        let entries = User::<StreamEntry>::new(asked.entries);
        let strides = User::<u32>::new(asked.strides);
        let mut offsets = [0; 4];
        let mut streams = Vec::new();
        for index in 0..asked.entry_count as usize {
            let entry = entries.at(index).read()?;
            let buffer = entry.slot as usize & 3;
            if entry.register != GAP {
                streams.push(StreamOutput {
                    stream: entry.stream,
                    buffer: entry.slot,
                    stride: if entry.slot < asked.stride_count {
                        strides.at(buffer).read()?
                    } else {
                        0
                    },
                    offset: offsets[buffer],
                    register: entry.register,
                    mask: entry.mask as u8,
                });
            }
            offsets[buffer] += (entry.mask & 0xf).count_ones() * 4;
        }
        Ok::<_, rikka_nt_abi::NtStatus>(Capture {
            streams,
            drawn: Some(asked.rasterized).filter(|stream| *stream != NONE),
        })
    };
    match read() {
        Ok(capture) => make_shader(owner, request.cast(), slot, Some(capture)),
        Err(status) => result::of(Err(status)),
    }
}

pub(super) fn destroy_shader(_owner: Owner, slot: Slot<Shader>) {
    slot.take();
}

fn keep<T: 'static>(slot: Slot<T>, object: Result<T, rikka_nt_abi::NtStatus>) -> u32 {
    result::of(object.and_then(|object| slot.put(Some(Box::new(object)))))
}

pub(super) fn create_layout(
    _owner: Owner,
    request: User<CreateLayout>,
    slot: Slot<InputLayout>,
) -> u32 {
    let layout = request.read().and_then(|asked| {
        let elements = User::<InputElement>::new(asked.elements);
        InputLayout::read(elements, asked.count)
    });
    keep(slot, layout)
}

pub(super) fn create_blend(_owner: Owner, request: User<BlendRequest>, slot: Slot<Blend>) -> u32 {
    keep(slot, request.read().map(|asked| Blend::new(&asked)))
}

pub(super) fn create_depth(
    _owner: Owner,
    request: User<DepthRequest>,
    slot: Slot<DepthRequest>,
) -> u32 {
    keep(slot, request.read())
}

pub(super) fn create_raster(
    _owner: Owner,
    request: User<RasterRequest>,
    slot: Slot<RasterRequest>,
) -> u32 {
    keep(slot, request.read())
}

pub(super) fn destroy_state<T: 'static>(_owner: Owner, slot: Slot<T>) {
    slot.take();
}

fn from_raw<T: 'static>(handle: u64) -> Option<&'static T> {
    use rikka_nt_kernel::subsystem::Argument as _;
    Slot::<T>::from_raw(handle).get()
}

pub(super) fn create(
    owner: Owner,
    request: User<CreatePipeline>,
    slot: Slot<Pipeline>,
    _runtime: u64,
) -> u32 {
    let made = || -> Result<(), Error> {
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let asked = request.read()?;
        let invalid = Error::Call(vk::Result::ERROR_INITIALIZATION_FAILED);
        let root = from_raw::<RootSignature>(asked.root).ok_or(invalid)?;
        let pipeline = if let Some(compute) = from_raw::<Shader>(asked.compute) {
            compute_pipeline(device, compute, root)?
        } else {
            graphics_pipeline(device, &asked, root)?
        };
        Ok(slot.put(Some(Box::new(pipeline)))?)
    };
    result::made(made())
}

pub(super) fn destroy(owner: Owner, slot: Slot<Pipeline>) {
    if let (Some(state), Some(pipeline)) = (owner.get(), slot.take()) {
        unsafe { state.gpu.raw.destroy_pipeline(pipeline.raw, None) };
    }
}

impl Shader {
    fn translated(&self, device: &Device, adaptation: &Adaptation) -> Result<Arc<Compiled>, Error> {
        translate(
            device,
            Source {
                code: &self.code,
                interface: &self.interface,
                adaptation,
            },
        )
    }
}

fn compute_pipeline(
    device: &Device,
    shader: &Shader,
    root: &RootSignature,
) -> Result<Pipeline, Error> {
    let adaptation = Adaptation {
        roots: Some(root.roots(Stage::Compute)),
        ..Adaptation::default()
    };
    let compiled = shader.translated(device, &adaptation)?;
    Ok(Pipeline {
        raw: device.compute_pipeline(&compiled.spirv, root.binding.seen(), compiled.wave_sizes)?,
        point: vk::PipelineBindPoint::COMPUTE,
        cuts_strips: false,
        has_captures: false,
        has_vertices: false,
        depth_bias: [0.0; 3],
        depth_format: None,
        layout: None,
        stack: None,
    })
}

const DYNAMIC: [vk::DynamicState; 6] = [
    vk::DynamicState::VIEWPORT_WITH_COUNT,
    vk::DynamicState::SCISSOR_WITH_COUNT,
    vk::DynamicState::BLEND_CONSTANTS,
    vk::DynamicState::STENCIL_REFERENCE,
    vk::DynamicState::DEPTH_BOUNDS,
    vk::DynamicState::DEPTH_BIAS,
];
const DYNAMIC_OF_VERTICES: [vk::DynamicState; 3] = [
    vk::DynamicState::PRIMITIVE_TOPOLOGY,
    vk::DynamicState::PRIMITIVE_RESTART_ENABLE,
    vk::DynamicState::VERTEX_INPUT_BINDING_STRIDE,
];

fn stencil_side(side: &StencilSide, [read, write, ..]: [u8; 4]) -> vk::StencilOpState {
    vk::StencilOpState {
        fail_op: stencil(side.fail),
        pass_op: stencil(side.pass),
        depth_fail_op: stencil(side.depth_fail),
        compare_op: compare(side.compare),
        compare_mask: read.into(),
        write_mask: write.into(),
        reference: 0,
    }
}

#[allow(clippy::too_many_lines)]
fn graphics_pipeline(
    device: &Device,
    asked: &CreatePipeline,
    root: &RootSignature,
) -> Result<Pipeline, Error> {
    const PATCHES: u32 = 4;
    const LINES: u32 = 2;
    const POINTS: u32 = 1;
    const WIREFRAME: u32 = 2;
    const CULL_FRONT: u32 = 2;
    const CULL_BACK: u32 = 3;
    let default_blend = Blend::default();
    let blend = from_raw::<Blend>(asked.blend).unwrap_or(&default_blend);
    let count = asked.target_count as usize;
    let formats: Vec<vk::Format> = asked.formats[..count.min(TARGETS)]
        .iter()
        .map(|number| Format::color(*number).map_or(vk::Format::UNDEFINED, |known| known.raw))
        .collect();
    let mut targets = [Component::Float; TARGETS];
    for (component, format) in targets.iter_mut().zip(&formats) {
        *component = match Numbers::of(*format) {
            Numbers::Real => Component::Float,
            Numbers::Signed => Component::Signed,
            Numbers::Unsigned => Component::Unsigned,
        };
    }
    let geometry = from_raw::<Shader>(asked.geometry);
    let capture = geometry.and_then(|shader| shader.capture.as_ref());
    let mesh = from_raw::<Shader>(asked.mesh);
    let pixel = from_raw::<Shader>(asked.pixel);
    let shaders: Vec<&Shader> = [
        from_raw::<Shader>(asked.amplification),
        mesh,
        from_raw::<Shader>(asked.vertex),
        from_raw::<Shader>(asked.hull),
        from_raw::<Shader>(asked.domain),
        geometry.filter(|shader| !shader.code.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let last = shaders.len().saturating_sub(1);
    let primitive_inputs = match (mesh, pixel) {
        (Some(mesh), Some(pixel)) => rikka_nt_shader::primitive_inputs(&mesh.code, &pixel.code)?,
        _ => Vec::new(),
    };
    let mut patch_points = 0;
    let mut translated = Vec::new();
    for (index, shader) in shaders.into_iter().chain(pixel).enumerate() {
        let is_pixel = shader.stage == Stage::Pixel;
        let adaptation = Adaptation {
            streams: capture
                .filter(|_| index == last)
                .map_or_else(Vec::new, |capture| capture.streams.clone()),
            targets: if is_pixel {
                targets
            } else {
                [Component::Float; TARGETS]
            },
            roots: Some(root.roots(shader.stage)),
            has_second_color: is_pixel && blend.has_second_color(),
            primitive_inputs: if is_pixel {
                primitive_inputs.clone()
            } else {
                Vec::new()
            },
            ..Adaptation::default()
        };
        let compiled = shader.translated(device, &adaptation)?;
        if shader.stage == Stage::Hull {
            patch_points = compiled.tessellation.input_points;
        }
        translated.push((stage_flags(shader.stage), compiled));
    }
    let modules: Vec<_> = translated
        .iter()
        .map(|(stage, compiled)| (*stage, &compiled.spirv))
        .collect();

    let layout = from_raw::<InputLayout>(asked.layout);
    let (bindings, attributes) = layout
        .map(|layout| layout.describe(&[]))
        .unwrap_or_default();
    let divisors: Vec<_> = bindings
        .iter()
        .filter(|binding| binding.input_rate == vk::VertexInputRate::INSTANCE)
        .map(|binding| {
            vk::VertexInputBindingDivisorDescriptionEXT::default()
                .binding(binding.binding)
                .divisor(binding.divisor)
        })
        .collect();
    let bindings: Vec<_> = bindings
        .iter()
        .map(|binding| {
            vk::VertexInputBindingDescription::default()
                .binding(binding.binding)
                .input_rate(binding.input_rate)
        })
        .collect();
    let attributes: Vec<_> = attributes
        .iter()
        .map(|attribute| {
            vk::VertexInputAttributeDescription::default()
                .location(attribute.location)
                .binding(attribute.binding)
                .format(attribute.format)
                .offset(attribute.offset)
        })
        .collect();
    let mut divisor_state = vk::PipelineVertexInputDivisorStateCreateInfoEXT::default()
        .vertex_binding_divisors(&divisors);
    let mut input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
    if !divisors.is_empty() {
        input = input.push_next(&mut divisor_state);
    }

    let assembly =
        vk::PipelineInputAssemblyStateCreateInfo::default().topology(match asked.topology {
            PATCHES => vk::PrimitiveTopology::PATCH_LIST,
            LINES => vk::PrimitiveTopology::LINE_LIST,
            POINTS => vk::PrimitiveTopology::POINT_LIST,
            _ => vk::PrimitiveTopology::TRIANGLE_LIST,
        });
    let mut origin = vk::PipelineTessellationDomainOriginStateCreateInfo::default()
        .domain_origin(vk::TessellationDomainOrigin::UPPER_LEFT);
    let tessellation = vk::PipelineTessellationStateCreateInfo::default()
        .patch_control_points(patch_points.max(1))
        .push_next(&mut origin);
    let viewport = vk::PipelineViewportStateCreateInfo::default();

    let raster = from_raw::<RasterRequest>(asked.raster);
    let clips = raster.is_none_or(|raster| raster.clips_depth != 0);
    let mut clip =
        vk::PipelineRasterizationDepthClipStateCreateInfoEXT::default().depth_clip_enable(clips);
    let drawn = capture.map_or(Some(0), |capture| capture.drawn);
    let mut stream = vk::PipelineRasterizationStateStreamCreateInfoEXT::default()
        .rasterization_stream(drawn.unwrap_or_default());
    let mut rasterization = vk::PipelineRasterizationStateCreateInfo::default()
        .line_width(1.0)
        .depth_bias_enable(true)
        .depth_clamp_enable(!clips)
        .rasterizer_discard_enable(drawn.is_none())
        .front_face(vk::FrontFace::CLOCKWISE)
        .push_next(&mut clip);
    if capture.is_some() {
        rasterization = rasterization.push_next(&mut stream);
    }
    let mut conservative = vk::PipelineRasterizationConservativeStateCreateInfoEXT::default()
        .conservative_rasterization_mode(vk::ConservativeRasterizationModeEXT::OVERESTIMATE);
    if raster.is_some_and(|raster| raster.conservative != 0) {
        rasterization = rasterization.push_next(&mut conservative);
    }
    if let Some(raster) = raster {
        rasterization = rasterization
            .polygon_mode(if raster.fill == WIREFRAME {
                vk::PolygonMode::LINE
            } else {
                vk::PolygonMode::FILL
            })
            .cull_mode(match raster.cull {
                CULL_FRONT => vk::CullModeFlags::FRONT,
                CULL_BACK => vk::CullModeFlags::BACK,
                _ => vk::CullModeFlags::NONE,
            })
            .front_face(if raster.front_is_counter_clockwise != 0 {
                vk::FrontFace::COUNTER_CLOCKWISE
            } else {
                vk::FrontFace::CLOCKWISE
            });
    }

    let forced = raster.map_or(0, |raster| raster.forced_samples);
    let samples = vk::SampleCountFlags::from_raw(asked.samples.max(forced).max(1));
    let mask = [asked.sample_mask, u32::MAX];
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(samples)
        .sample_mask(&mask)
        .alpha_to_coverage_enable(blend.covers_by_alpha);

    let mut depth = vk::PipelineDepthStencilStateCreateInfo::default().max_depth_bounds(1.0);
    if let Some(state) = from_raw::<DepthRequest>(asked.depth) {
        depth = depth
            .depth_test_enable(state.is_tested != 0)
            .depth_write_enable(state.is_tested != 0 && state.is_written != 0)
            .depth_compare_op(compare(state.compare))
            .stencil_test_enable(state.has_stencil != 0)
            .front(stencil_side(&state.front, state.front_masks))
            .back(stencil_side(&state.back, state.back_masks))
            .depth_bounds_test_enable(state.has_bounds != 0);
    }

    let targets: Vec<_> = (0..formats.len())
        .map(|index| {
            let equation = &blend.equations[index];
            vk::PipelineColorBlendAttachmentState {
                blend_enable: blend.enabled[index],
                src_color_blend_factor: equation.src_color_blend_factor,
                dst_color_blend_factor: equation.dst_color_blend_factor,
                color_blend_op: equation.color_blend_op,
                src_alpha_blend_factor: equation.src_alpha_blend_factor,
                dst_alpha_blend_factor: equation.dst_alpha_blend_factor,
                alpha_blend_op: equation.alpha_blend_op,
                color_write_mask: blend.masks[index],
            }
        })
        .collect();
    let color = vk::PipelineColorBlendStateCreateInfo::default()
        .logic_op_enable(blend.logic.is_some())
        .logic_op(blend.logic.unwrap_or(vk::LogicOp::COPY))
        .attachments(&targets);
    let depth_format = device.gpu.depth_format(asked.depth_format);
    let format_with = |aspect: vk::ImageAspectFlags| {
        depth_format
            .filter(|format| format.aspects().contains(aspect))
            .map_or(vk::Format::UNDEFINED, |format| format.raw)
    };
    let rendering = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&formats)
        .depth_attachment_format(format_with(vk::ImageAspectFlags::DEPTH))
        .stencil_attachment_format(format_with(vk::ImageAspectFlags::STENCIL));
    let mut dynamic: SmallVec<[_; DYNAMIC.len() + DYNAMIC_OF_VERTICES.len() + 3]> =
        SmallVec::from_slice(&DYNAMIC);
    if mesh.is_none() {
        dynamic.extend(DYNAMIC_OF_VERTICES);
    }
    if device.positions.is_some() {
        dynamic.push(vk::DynamicState::SAMPLE_LOCATIONS_ENABLE_EXT);
        dynamic.push(vk::DynamicState::SAMPLE_LOCATIONS_EXT);
    }
    let mut flags = vk::PipelineCreateFlags::empty();
    if device.rates.is_some() {
        dynamic.push(vk::DynamicState::FRAGMENT_SHADING_RATE_KHR);
        flags |= vk::PipelineCreateFlags::RENDERING_FRAGMENT_SHADING_RATE_ATTACHMENT_KHR;
    }
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
    let information = vk::GraphicsPipelineCreateInfo::default()
        .flags(flags)
        .vertex_input_state(&input)
        .input_assembly_state(&assembly)
        .tessellation_state(&tessellation)
        .viewport_state(&viewport)
        .rasterization_state(&rasterization)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth)
        .color_blend_state(&color)
        .dynamic_state(&dynamic);
    Ok(Pipeline {
        raw: device.pipeline_with(&modules, root.binding.seen(), information, rendering)?,
        point: vk::PipelineBindPoint::GRAPHICS,
        cuts_strips: asked.strip_cut != 0,
        has_captures: capture.is_some(),
        has_vertices: mesh.is_none(),
        depth_bias: raster.map_or([0.0; 3], |raster| {
            [raster.bias, raster.bias_clamp, raster.bias_slope]
        }),
        depth_format,
        layout: None,
        stack: None,
    })
}

const _: () = assert!(size_of::<CreatePipeline>() == 224);
const _: () = assert!(size_of::<DepthRequest>() == 88);
