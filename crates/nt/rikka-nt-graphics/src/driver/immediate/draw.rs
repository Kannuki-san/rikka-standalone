use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use ash::vk;
use rikka_nt_shader::Stage;
use smallvec::SmallVec;

use super::bound::{Constants, Dirty, GRAPHICS_STAGES, STAGES, STREAMS, VERTEX_BUFFERS};
use super::context::{Clear, Context, Garbage};
use super::hazards::{Phase, Use, phase_of};
use super::joined::Stages;
use super::program::{Made, Program};
use super::resource::{LONGEST_CONSTANTS, Resource};
use super::shader::{Shader, Used, Uses};
use super::view::{Range, Seen, ShaderView, TargetView};
use crate::driver::stage_flags;
use crate::driver::state::{
    Blend, DepthRequest, RasterRequest, StencilSide, TARGETS, compare, stencil, topology,
};
use crate::gpu::{Attachments, Draft, Error, Format};
use rikka_nt_hazards::Phases;

const LONG_LINK: Duration = Duration::from_millis(1);

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::driver) struct Drawn {
    is_indexed: bool,
    arguments: Option<&'static Resource>,
}

impl Drawn {
    pub(in crate::driver) const PLAIN: Self = Self {
        is_indexed: false,
        arguments: None,
    };
    pub(in crate::driver) const INDEXED: Self = Self {
        is_indexed: true,
        arguments: None,
    };

    fn with(is_indexed: bool, arguments: &'static Resource) -> Self {
        Self {
            is_indexed,
            arguments: Some(arguments),
        }
    }
}

impl Context {
    pub(in crate::driver) fn clear_parts(
        &mut self,
        clear: Clear,
        areas: &[vk::Rect2D],
    ) -> Result<(), Error> {
        let Clear {
            target,
            value,
            aspects,
        } = clear;
        let commands = self.use_alone(&[Use::writing(target.resource, target.phase())])?;
        begin_alone(&self.device.raw, commands, target, aspects, None);
        let attachments = [vk::ClearAttachment {
            aspect_mask: aspects,
            color_attachment: 0,
            clear_value: value,
        }];
        let areas: Vec<_> = areas
            .iter()
            .map(|area| vk::ClearRect {
                rect: *area,
                base_array_layer: 0,
                layer_count: target.layer_count,
            })
            .collect();
        self.if_wanted(commands, |raw| unsafe {
            raw.cmd_clear_attachments(commands, &attachments, &areas);
        });
        unsafe { self.device.raw.cmd_end_rendering(commands) };
        Ok(())
    }

    pub(in crate::driver) fn clear_target(&mut self, clear: Clear) -> Result<(), Error> {
        if self.bound.predicate.is_some() {
            return self.clear_parts(clear, &[clear.target.extent.into()]);
        }
        let index = self
            .bound
            .targets
            .iter()
            .position(|target| target.is_some_and(|target| std::ptr::eq(target, clear.target)));
        let is_depth = !clear.aspects.contains(vk::ImageAspectFlags::COLOR);
        let is_attached = index.is_some()
            || self
                .bound
                .depth
                .is_some_and(|depth| std::ptr::eq(depth, clear.target));
        self.admit_fresh()?;
        if self.is_drawing && is_attached && !self.dirty.has(Dirty::TARGETS) {
            let commands = self.commands()?;
            let attachments = [vk::ClearAttachment {
                aspect_mask: clear.aspects,
                color_attachment: if is_depth {
                    0
                } else {
                    index.unwrap_or(0) as u32
                },
                clear_value: clear.value,
            }];
            let areas = [vk::ClearRect {
                rect: clear.target.extent.into(),
                base_array_layer: 0,
                layer_count: clear.target.layer_count,
            }];
            unsafe {
                self.device
                    .raw
                    .cmd_clear_attachments(commands, &attachments, &areas);
            }
            return Ok(());
        }
        self.end_drawing();
        self.clears.retain(|other| {
            !std::ptr::eq(other.target, clear.target) || !clear.aspects.contains(other.aspects)
        });
        self.clears.push(clear);
        Ok(())
    }

    pub(in crate::driver) fn flush_clears(&mut self) -> Result<(), Error> {
        for clear in std::mem::take(&mut self.clears) {
            self.end_drawing();
            self.guard(&[Use::writing(clear.target.resource, clear.target.phase())])?;
            let commands = self.commands()?;
            let raw = &self.device.raw;
            begin_alone(raw, commands, clear.target, clear.aspects, Some(&clear));
            unsafe { raw.cmd_end_rendering(commands) };
        }
        Ok(())
    }

    fn take_clear(&mut self, target: &TargetView, aspect: vk::ImageAspectFlags) -> Option<Clear> {
        let index = self.clears.iter().position(|clear| {
            std::ptr::eq(clear.target, target) && clear.aspects.contains(aspect)
        })?;
        let clear = self.clears[index];
        let rest = clear.aspects & !aspect;
        if rest.is_empty() {
            self.clears.remove(index);
        } else {
            self.clears[index].aspects = rest;
        }
        Some(clear)
    }

    fn begin_drawing(&mut self) -> Result<(), Error> {
        let targets = self.bound.targets;
        let depth = self.bound.depth;
        let mut area = vk::Extent2D {
            width: u32::MAX,
            height: u32::MAX,
        };
        let mut layers = u32::MAX;
        for target in self.bound.attached() {
            area.width = area.width.min(target.extent.width);
            area.height = area.height.min(target.extent.height);
            layers = layers.min(target.layer_count);
        }
        if layers == u32::MAX {
            const LARGEST: u32 = 16384;
            area = vk::Extent2D {
                width: LARGEST,
                height: LARGEST,
            };
            layers = 1;
        }
        let count = self.bound.target_count();
        let mut colors = Vec::with_capacity(count);
        for target in &targets[..count] {
            colors.push(match target {
                Some(target) => {
                    let clear = self.take_clear(target, vk::ImageAspectFlags::COLOR);
                    attachment(target, clear.as_ref())
                }
                None => vk::RenderingAttachmentInfo::default(),
            });
        }
        let mut rendering = vk::RenderingInfo::default()
            .render_area(area.into())
            .layer_count(layers)
            .color_attachments(&colors);
        let mut depths = [vk::RenderingAttachmentInfo::default(); 2];
        if let Some(depth) = depth {
            for (slot, aspect) in depths
                .iter_mut()
                .zip([vk::ImageAspectFlags::DEPTH, vk::ImageAspectFlags::STENCIL])
            {
                if depth.aspects.contains(aspect) {
                    let clear = self.take_clear(depth, aspect);
                    *slot = attachment(depth, clear.as_ref());
                }
            }
            rendering = rendering
                .depth_attachment(&depths[0])
                .stencil_attachment(&depths[1]);
        }
        let commands = self.commands()?;
        self.close_counters(commands, None);
        unsafe { self.device.raw.cmd_begin_rendering(commands, &rendering) };
        self.is_drawing = true;
        self.dirty.clear(Dirty::TARGETS);
        let attachments = self.attachments();
        if self.pipelines.draw_to(attachments) {
            self.dirty |= Dirty::SHADERS;
        }
        self.dirty |= Dirty::RASTER;
        Ok(())
    }

    fn is_target(&self, resource: &Resource) -> bool {
        resource.can_be_target.load(Relaxed) && { self.bound.attached() }
            .any(|target| std::ptr::eq(target.resource, resource))
    }

    fn each_use(&self, parts: Dirty, drawn: Drawn, mut see: impl FnMut(Use<'static>)) {
        for stage in &STAGES[..GRAPHICS_STAGES] {
            if parts.has(Dirty::set(*stage))
                && let Some(shader) = self.made(*stage)
            {
                self.used_by(*stage, shader, parts)
                    .filter(|used| !self.is_target(used.resource))
                    .for_each(&mut see);
            }
        }
        if parts.has(Dirty::VERTICES) {
            let vertices = self.bound.vertices.iter().flatten();
            let vertices = vertices.filter_map(|vertices| vertices.origin.resource());
            vertices.for_each(|resource| see(Use::reading(resource, Phase::Inputs)));
        }
        if drawn.is_indexed
            && parts.has(Dirty::INDICES)
            && let Some(resource) = self
                .bound
                .indices
                .and_then(|indices| indices.origin.resource())
        {
            see(Use::reading(resource, Phase::Inputs));
        }
        if parts.has(Dirty::TARGETS) {
            for target in self.bound.attached() {
                see(Use::writing(target.resource, target.phase()));
            }
        }
        if parts.has(Dirty::STREAMS) {
            for stream in self.bound.streams.iter().flatten() {
                see(Use::writing(stream.resource, Phase::Streams));
            }
        }
        if let Some(arguments) = drawn.arguments {
            see(Use::reading(arguments, Phase::Arguments));
        }
    }

    fn guard_draw(&mut self, drawn: Drawn) -> Result<(), Error> {
        let mut uses = std::mem::take(&mut self.uses);
        let mut parts = self.dirty.and(self.writing);
        let needed = loop {
            if !self.is_drawing {
                self.flush_foreign_clears()?;
                parts = Dirty::ALL;
            }
            uses.clear();
            self.each_use(parts, drawn, |used| uses.push(used));
            let mut needed = Phases::default();
            for used in &uses {
                needed |= self.needed(used);
            }
            if needed.is_empty() || !self.is_drawing {
                break needed;
            }
            self.end_drawing();
        };
        self.show(needed)?;
        for used in &uses {
            self.note(used);
        }
        self.uses = uses;
        Ok(())
    }

    fn flush_foreign_clears(&mut self) -> Result<(), Error> {
        let is_foreign = |clear: &Clear| {
            let mut attached = self.bound.attached();
            !attached.any(|target| std::ptr::eq(target, clear.target))
        };
        if self.clears.iter().any(is_foreign) {
            self.flush_clears()?;
        }
        Ok(())
    }

    fn used_by(
        &self,
        stage: Stage,
        shader: &'static Made,
        parts: Dirty,
    ) -> impl Iterator<Item = Use<'static>> {
        let phase = phase_of(stage);
        let bindings = self.bound.stage(stage);
        let uses = &shader.uses;
        let within = |part: Dirty, used: &'static [Used]| {
            if parts.has(part) { used } else { &[] }
        };
        let views = Dirty::views(stage);
        let constants = within(Dirty::constants(stage), &uses.constants);
        let constants = constants.iter().filter_map(move |used| {
            match bindings.constants[used.register as usize]? {
                Constants::Bound { resource, .. } => Some(Use::reading(resource, Phase::Constants)),
                Constants::Loose { .. } => None,
            }
        });
        let resources = within(views, &uses.resources)
            .iter()
            .filter_map(move |used| {
                let view = bindings.resources[used.register as usize]?;
                Some(Use::reading(view.resource, phase))
            });
        let unordered = within(views, &uses.unordered)
            .iter()
            .filter_map(move |used| {
                let view = self.unordered_view(stage, used.register)?;
                Some(if used.changes {
                    Use::writing(view.resource, phase)
                } else {
                    Use::reading(view.resource, phase)
                })
            });
        constants.chain(resources).chain(unordered)
    }

    fn unordered_view(&self, stage: Stage, register: u32) -> Option<&'static ShaderView> {
        let views = if stage == Stage::Compute {
            &self.bound.compute_unordered
        } else {
            &self.bound.unordered
        };
        views[register as usize]
    }

    fn write_view(
        &self,
        set: &mut Draft,
        at: usize,
        view: Option<&ShaderView>,
        kind: vk::DescriptorType,
    ) {
        let descriptors = &self.device.descriptors;
        let is_image = matches!(
            kind,
            vk::DescriptorType::SAMPLED_IMAGE | vk::DescriptorType::STORAGE_IMAGE
        );
        match view.map(|view| (&view.seen, view.resource)) {
            Some((Seen::Image { descriptor, .. }, _)) if is_image => {
                set.write(at, descriptor.bytes());
            }
            Some((Seen::Buffer(range), resource)) if !is_image => {
                let Range {
                    offset,
                    len,
                    format,
                } = *range;
                let address = resource.buffer().map_or(0, |place| place.address);
                let len = len.min(resource.len.saturating_sub(offset));
                if len > 0 {
                    let descriptor = descriptors.buffer(kind, address + offset, len, format);
                    set.write(at, descriptor.bytes());
                } else {
                    set.write(at, descriptors.nothing(kind).bytes());
                }
            }
            _ => set.write(at, descriptors.nothing(kind).bytes()),
        }
    }

    fn write_set(&mut self, stage: Stage) -> Result<Option<u64>, Error> {
        const CONSTANTS: vk::DescriptorType = vk::DescriptorType::UNIFORM_BUFFER;
        let Some(shader) = self.made(stage) else {
            return Ok(None);
        };
        let uses = &shader.uses;
        if uses.len == 0 {
            return Ok(None);
        }
        let device = self.device;
        let descriptors = &device.descriptors;
        let slice = self
            .descriptors
            .take(device, uses.len as u64, descriptors.alignment)?;
        let mut set = std::mem::take(&mut self.drafts[stage as usize]);
        let bindings = self.bound.stage(stage);
        let nothing = vk::Format::UNDEFINED;
        let has_new_views = self.dirty.has(Dirty::views(stage));
        for used in &uses.constants {
            let (address, len) = match bindings.constants[used.register as usize] {
                Some(Constants::Bound {
                    resource,
                    offset,
                    len,
                }) => {
                    let Some(place) = resource.buffer() else {
                        continue;
                    };
                    let is_whole = offset == 0 && len == resource.len.min(LONGEST_CONSTANTS);
                    if let Some(descriptor) = place.constants.as_ref().filter(|_| is_whole) {
                        set.write(used.at, descriptor.bytes());
                        continue;
                    }
                    (place.address + offset, len)
                }
                Some(Constants::Loose { address, len }) => (address, len),
                None => {
                    set.write(used.at, descriptors.nothing(CONSTANTS).bytes());
                    continue;
                }
            };
            let descriptor = descriptors.buffer(CONSTANTS, address, len, nothing);
            set.write(used.at, descriptor.bytes());
        }
        if has_new_views {
            self.write_views(&mut set, stage, uses);
        }
        set.copy_to(&slice, &uses.lines);
        self.drafts[stage as usize] = set;
        Ok(Some(slice.offset))
    }

    fn write_views(&self, set: &mut Draft, stage: Stage, uses: &Uses) {
        const MEMORY: vk::DescriptorType = vk::DescriptorType::STORAGE_BUFFER;
        let descriptors = &self.device.descriptors;
        let bindings = self.bound.stage(stage);
        for used in &uses.samplers {
            if let Some(sampler) = bindings.samplers[used.register as usize] {
                set.write(used.at, sampler.descriptor.bytes());
            }
        }
        for used in &uses.resources {
            let blank = || Some(self.bound.blanks.as_ref()?[used.shape? as usize]);
            let view = bindings.resources[used.register as usize].or_else(blank);
            self.write_view(set, used.at, view, used.kind);
        }
        for used in &uses.unordered {
            let view = self.unordered_view(stage, used.register);
            self.write_view(set, used.at, view, used.kind);
        }
        for used in &uses.counters {
            let counter = self
                .unordered_view(stage, used.register)
                .and_then(|view| view.counter.as_ref());
            match counter {
                Some(counter) => {
                    let nothing = vk::Format::UNDEFINED;
                    let descriptor = descriptors.buffer(MEMORY, counter.address, 4, nothing);
                    set.write(used.at, descriptor.bytes());
                }
                None => set.write(used.at, descriptors.nothing(MEMORY).bytes()),
            }
        }
    }

    fn bind_sets(
        &mut self,
        commands: vk::CommandBuffer,
        point: vk::PipelineBindPoint,
        stages: &[Stage],
    ) -> Result<(), Error> {
        let mut needs_buffer = self.dirty.take(Dirty::DESCRIPTOR_BUFFER);
        if needs_buffer {
            self.dirty |= Dirty::ALL_SETS;
        }
        let mut offsets = [None; GRAPHICS_STAGES];
        loop {
            let block = self.descriptors.base();
            for stage in stages {
                if self.dirty.has(Dirty::set(*stage)) {
                    offsets[stage.set() as usize] = self.write_set(*stage)?;
                }
            }
            if block == self.descriptors.base() {
                break;
            }
            offsets = [None; GRAPHICS_STAGES];
            needs_buffer = true;
            self.dirty |= Dirty::ALL_SETS;
        }
        let base = self.descriptors.base();
        if needs_buffer && base != 0 {
            self.device.bind_descriptor_buffer(commands, base);
        } else if needs_buffer {
            self.dirty |= Dirty::DESCRIPTOR_BUFFER;
        }
        let descriptors = &self.device.descriptors;
        let layout = if point == vk::PipelineBindPoint::COMPUTE {
            descriptors.compute
        } else {
            descriptors.graphics
        };
        let loader = &self.device.descriptor_buffers;
        let mut first = 0;
        while first < offsets.len() {
            let mut run = [0; GRAPHICS_STAGES];
            let mut len = 0;
            while let Some(Some(offset)) = offsets.get(first + len) {
                run[len] = *offset;
                len += 1;
            }
            if len > 0 {
                unsafe {
                    loader.cmd_set_descriptor_buffer_offsets(
                        commands,
                        point,
                        layout,
                        first as u32,
                        &[0; GRAPHICS_STAGES][..len],
                        &run[..len],
                    );
                }
            }
            first += len + 1;
        }
        for stage in stages {
            self.dirty.clear(Dirty::set(*stage));
        }
        Ok(())
    }

    fn samples(&self) -> vk::SampleCountFlags {
        let forced = self.bound.raster.map_or(0, |raster| raster.forced_samples);
        if forced > 0 {
            return vk::SampleCountFlags::from_raw(forced);
        }
        self.bound
            .targets
            .iter()
            .flatten()
            .copied()
            .chain(self.bound.depth)
            .next()
            .map_or(vk::SampleCountFlags::TYPE_1, |target| target.samples)
    }

    fn set_static(&self, commands: vk::CommandBuffer) {
        let raw = &self.device.raw;
        unsafe {
            raw.cmd_set_depth_bounds_test_enable(commands, false);
            raw.cmd_set_depth_bounds(commands, 0.0, 1.0);
            raw.cmd_set_line_width(commands, 1.0);
            self.device
                .dynamic
                .cmd_set_alpha_to_one_enable(commands, false);
            self.device.dynamic.cmd_set_tessellation_domain_origin(
                commands,
                vk::TessellationDomainOrigin::UPPER_LEFT,
            );
        }
    }

    fn set_viewports(&self, commands: vk::CommandBuffer) {
        let count = self.bound.viewport_count.max(1);
        let viewports: Vec<vk::Viewport> = self.bound.viewports[..count]
            .iter()
            .map(|viewport| vk::Viewport {
                y: viewport.y + viewport.height,
                width: viewport.width.max(1.0),
                height: -viewport.height.max(1.0),
                ..*viewport
            })
            .collect();
        let has_scissor = self
            .bound
            .raster
            .is_some_and(|raster| raster.has_scissor != 0);
        let scissors: Vec<vk::Rect2D> = if has_scissor {
            self.bound.scissors[..count].to_vec()
        } else {
            const WHOLE: u32 = i32::MAX as u32;
            let whole = vk::Extent2D {
                width: WHOLE,
                height: WHOLE,
            };
            vec![whole.into(); count]
        };
        unsafe {
            self.device
                .raw
                .cmd_set_viewport_with_count(commands, &viewports);
            self.device
                .raw
                .cmd_set_scissor_with_count(commands, &scissors);
        }
    }

    fn depth_format(&self) -> Option<Format> {
        let depth = self.bound.depth?;
        depth.resource.texture().map(|texture| texture.format)
    }

    fn set_raster(&self, commands: vk::CommandBuffer) {
        const WIREFRAME: u32 = 2;
        const CULL_FRONT: u32 = 2;
        const CULL_BACK: u32 = 3;
        let default = RasterRequest::default();
        let raster = self.bound.raster.unwrap_or(&default);
        let raw = &self.device.raw;
        let dynamic = &self.device.dynamic;
        let samples = self.samples();
        let has_bias = raster.bias != 0 || raster.bias_slope != 0.0;
        unsafe {
            dynamic.cmd_set_polygon_mode(
                commands,
                if raster.fill == WIREFRAME {
                    vk::PolygonMode::LINE
                } else {
                    vk::PolygonMode::FILL
                },
            );
            raw.cmd_set_cull_mode(
                commands,
                match raster.cull {
                    CULL_FRONT => vk::CullModeFlags::FRONT,
                    CULL_BACK => vk::CullModeFlags::BACK,
                    _ => vk::CullModeFlags::NONE,
                },
            );
            raw.cmd_set_front_face(
                commands,
                if raster.front_is_counter_clockwise != 0 {
                    vk::FrontFace::COUNTER_CLOCKWISE
                } else {
                    vk::FrontFace::CLOCKWISE
                },
            );
            raw.cmd_set_depth_bias_enable(commands, has_bias);
            self.device.bias_depth(
                commands,
                self.depth_format(),
                [raster.bias as f32, raster.bias_clamp, raster.bias_slope],
            );
            dynamic.cmd_set_depth_clamp_enable(commands, raster.clips_depth == 0);
            dynamic.cmd_set_depth_clip_enable(commands, raster.clips_depth != 0);
            dynamic.cmd_set_rasterization_samples(commands, samples);
            dynamic.cmd_set_sample_mask(commands, samples, &[self.bound.sample_mask]);
            if self.device.abilities.has_conservative_raster {
                dynamic.cmd_set_conservative_rasterization_mode(
                    commands,
                    if raster.is_conservative != 0 {
                        vk::ConservativeRasterizationModeEXT::OVERESTIMATE
                    } else {
                        vk::ConservativeRasterizationModeEXT::DISABLED
                    },
                );
                dynamic.cmd_set_extra_primitive_overestimation_size(commands, 0.0);
            }
        }
    }

    fn set_depth(&self, commands: vk::CommandBuffer) {
        let default = DepthRequest::default();
        let state = self.bound.depth_state.unwrap_or(&default);
        let raw = &self.device.raw;
        let has_depth = self
            .bound
            .depth
            .is_some_and(|depth| depth.aspects.contains(vk::ImageAspectFlags::DEPTH));
        let has_stencil = self
            .bound
            .depth
            .is_some_and(|depth| depth.aspects.contains(vk::ImageAspectFlags::STENCIL));
        let [read_mask, write_mask, ..] = state.stencil_masks;
        unsafe {
            raw.cmd_set_depth_test_enable(commands, has_depth && state.is_tested != 0);
            raw.cmd_set_depth_write_enable(
                commands,
                has_depth && state.is_tested != 0 && state.is_written != 0,
            );
            raw.cmd_set_depth_compare_op(commands, compare(state.compare));
            raw.cmd_set_stencil_test_enable(commands, has_stencil && state.has_stencil != 0);
            for (face, side) in [
                (vk::StencilFaceFlags::FRONT, state.front),
                (vk::StencilFaceFlags::BACK, state.back),
            ] {
                let StencilSide {
                    fail,
                    depth_fail,
                    pass,
                    compare: when,
                } = side;
                raw.cmd_set_stencil_op(
                    commands,
                    face,
                    stencil(fail),
                    stencil(pass),
                    stencil(depth_fail),
                    compare(when),
                );
                raw.cmd_set_stencil_compare_mask(commands, face, read_mask.into());
                raw.cmd_set_stencil_write_mask(commands, face, write_mask.into());
                raw.cmd_set_stencil_reference(commands, face, self.bound.stencil_reference);
            }
        }
    }

    fn set_blend(&self, commands: vk::CommandBuffer) {
        let default = Blend::default();
        let blend = self.bound.blend.unwrap_or(&default);
        let dynamic = &self.device.dynamic;
        unsafe {
            dynamic.cmd_set_alpha_to_coverage_enable(commands, blend.covers_by_alpha);
            dynamic.cmd_set_logic_op_enable(commands, blend.logic.is_some());
            self.device
                .dynamic2
                .cmd_set_logic_op(commands, blend.logic.unwrap_or(vk::LogicOp::COPY));
            dynamic.cmd_set_color_blend_enable(commands, 0, &blend.enabled[..TARGETS]);
            dynamic.cmd_set_color_blend_equation(commands, 0, &blend.equations);
            dynamic.cmd_set_color_write_mask(commands, 0, &blend.masks);
            self.device
                .raw
                .cmd_set_blend_constants(commands, &self.bound.blend_constants);
        }
    }

    fn made(&self, stage: Stage) -> Option<&'static Made> {
        match stage {
            Stage::Compute => self.bound.shader(stage)?.made(),
            _ => self.made[stage as usize],
        }
    }

    fn know_shaders(&mut self) {
        self.writing = Dirty::NONE;
        for (stage, slot) in STAGES.into_iter().zip(&mut self.made) {
            *slot = self.bound.shader(stage).and_then(Shader::made);
            if slot.is_some_and(|made| made.uses.has_changes()) {
                self.writing |= Dirty::views(stage);
            }
        }
    }

    fn bind_shaders(&mut self, commands: vk::CommandBuffer) -> Result<(), Error> {
        let shaders: Stages = std::array::from_fn(|index| self.bound.shader(STAGES[index]));
        if self.device.gpu.links_shaders() {
            let begun = tracing::enabled!(tracing::Level::DEBUG).then(Instant::now);
            let pipeline = self.pipelines.of(self.device, &shaders)?;
            if let Some(took) = begun
                .map(|begun| begun.elapsed())
                .filter(|took| *took > LONG_LINK)
            {
                tracing::debug!(?took, "draw waited for linking");
            }
            let point = vk::PipelineBindPoint::GRAPHICS;
            unsafe { self.device.raw.cmd_bind_pipeline(commands, point, pipeline) };
            return Ok(());
        }
        let stages: [vk::ShaderStageFlags; GRAPHICS_STAGES] =
            std::array::from_fn(|index| stage_flags(STAGES[index]));
        let shaders = self.made.map(|made| match made.map(|made| made.program) {
            Some(Program::Object(raw)) => raw,
            _ => vk::ShaderEXT::null(),
        });
        unsafe {
            self.device
                .shaders
                .cmd_bind_shaders(commands, &stages, &shaders);
        }
        Ok(())
    }

    fn attachments(&self) -> Attachments {
        let format = |target: Option<&TargetView>| {
            target.map_or(vk::Format::UNDEFINED, |target| target.format)
        };
        let depth_with = |aspect: vk::ImageAspectFlags| {
            format(
                self.bound
                    .depth
                    .filter(|depth| depth.aspects.contains(aspect)),
            )
        };
        Attachments {
            colors: self.bound.targets.map(format),
            color_count: self.bound.target_count(),
            depth: depth_with(vk::ImageAspectFlags::DEPTH),
            stencil: depth_with(vk::ImageAspectFlags::STENCIL),
        }
    }

    pub(in crate::driver) fn forget_pipelines(&mut self, shader: &Shader) {
        for pipeline in self.pipelines.forget(&shader.numbers()) {
            self.discard(Garbage::Pipeline(pipeline));
        }
    }

    fn bind_vertices(&mut self, commands: vk::CommandBuffer) {
        let named = self
            .bound
            .layout
            .iter()
            .flat_map(|layout| &layout.attributes);
        let named = named.map(|attribute| attribute.slot as usize + 1).max();
        let given = self.bound.vertices.iter().rposition(Option::is_some);
        let given = given.map_or(0, |last| last + 1);
        let count = named.map_or(given, |named| named.max(given));
        if count == 0 {
            return;
        }
        let mut buffers = [vk::Buffer::null(); VERTEX_BUFFERS];
        let mut offsets = [0; VERTEX_BUFFERS];
        let places = buffers.iter_mut().zip(&mut offsets);
        for (vertices, (to, at)) in self.bound.vertices[..count].iter().zip(places) {
            let bound = vertices.and_then(|vertices| {
                let (buffer, offset, _) = vertices.origin.place()?;
                Some((buffer, offset + vertices.offset))
            });
            (*to, *at) = bound.unwrap_or_default();
        }
        unsafe {
            self.device.raw.cmd_bind_vertex_buffers(
                commands,
                0,
                &buffers[..count],
                &offsets[..count],
            );
        }
    }

    fn prepare(&mut self, drawn: Drawn) -> Result<Option<vk::CommandBuffer>, Error> {
        self.admit_fresh()?;
        let deciding = Dirty::SHADERS.and(Dirty::TARGETS).and(Dirty::BLEND);
        if self.dirty.has(deciding) && self.bound.settle_shaders() {
            self.dirty |= Dirty::SHADERS;
        }
        if self.dirty.has(Dirty::SHADERS) {
            self.know_shaders();
        }
        if self.made(Stage::Vertex).is_none() {
            return Ok(None);
        }
        let captured = Dirty::STREAMS.and(Dirty::SHADERS);
        if self.dirty.has(Dirty::TARGETS) || self.is_capturing && self.dirty.has(captured) {
            self.end_drawing();
        }
        self.guard_draw(drawn)?;
        if !self.is_drawing {
            self.begin_drawing()?;
        }
        let commands = self.commands()?;
        self.dirty.clear(Dirty::STREAMS);
        if self.dirty.take(Dirty::STATIC) {
            self.set_static(commands);
        }
        if self.dirty.take(Dirty::SHADERS) {
            self.bind_shaders(commands)?;
            let drawn = self.bound.drawn_stream();
            unsafe {
                self.device
                    .raw
                    .cmd_set_rasterizer_discard_enable(commands, drawn.is_none());
                self.device
                    .dynamic
                    .cmd_set_rasterization_stream(commands, drawn.unwrap_or_default());
            }
        }
        if self.dirty.take(Dirty::VIEWPORTS) {
            self.set_viewports(commands);
        }
        if self.dirty.take(Dirty::RASTER) {
            self.set_raster(commands);
            self.set_depth(commands);
            self.dirty.clear(Dirty::DEPTH);
        }
        if self.dirty.take(Dirty::DEPTH) {
            self.set_depth(commands);
        }
        if self.dirty.take(Dirty::BLEND) {
            self.set_blend(commands);
        }
        if self.dirty.take(Dirty::INPUT) {
            let (bindings, attributes) = self
                .bound
                .layout
                .map(|layout| layout.describe(&self.bound.strides))
                .unwrap_or_default();
            unsafe {
                self.device
                    .vertex_input
                    .cmd_set_vertex_input(commands, &bindings, &attributes);
            }
        }
        if self.dirty.take(Dirty::VERTICES) {
            self.bind_vertices(commands);
        }
        if self.dirty.take(Dirty::TOPOLOGY) {
            let restarts = self.bound.restarts_strips;
            let (topology, points) = topology(self.bound.topology);
            let is_strip = matches!(
                topology,
                vk::PrimitiveTopology::LINE_STRIP
                    | vk::PrimitiveTopology::TRIANGLE_STRIP
                    | vk::PrimitiveTopology::LINE_STRIP_WITH_ADJACENCY
                    | vk::PrimitiveTopology::TRIANGLE_STRIP_WITH_ADJACENCY
            );
            unsafe {
                self.device
                    .raw
                    .cmd_set_primitive_topology(commands, topology);
                self.device
                    .raw
                    .cmd_set_primitive_restart_enable(commands, is_strip && restarts);
                self.device
                    .dynamic2
                    .cmd_set_patch_control_points(commands, points.max(1));
            }
        }
        if drawn.is_indexed && self.dirty.take(Dirty::INDICES) {
            let Some(indices) = self.bound.indices else {
                return Ok(None);
            };
            if let Some((buffer, offset, len)) = indices.origin.place() {
                let len = len.saturating_sub(indices.offset);
                unsafe {
                    self.device.maintenance5.cmd_bind_index_buffer2(
                        commands,
                        buffer,
                        offset + indices.offset,
                        len,
                        indices.kind,
                    );
                }
            }
        }
        self.bind_sets(
            commands,
            vk::PipelineBindPoint::GRAPHICS,
            &STAGES[..GRAPHICS_STAGES],
        )?;
        Ok(Some(commands))
    }

    pub(in crate::driver) fn draw(
        &mut self,
        drawn: Drawn,
        draw: impl FnOnce(&ash::Device, vk::CommandBuffer),
    ) -> Result<(), Error> {
        let Some(commands) = self.prepare(drawn)? else {
            return Ok(());
        };
        if self.wants_counters {
            self.open_counters(commands)?;
        }
        if !self.is_capturing && self.bound.streams.iter().any(Option::is_some) {
            self.begin_capture(commands);
        }
        self.if_wanted(commands, |raw| draw(raw, commands));
        self.draw_count += 1;
        Ok(())
    }

    pub(in crate::driver) fn if_wanted(
        &self,
        commands: vk::CommandBuffer,
        record: impl FnOnce(&ash::Device),
    ) {
        let Some(predicate) = self.bound.predicate else {
            return record(&self.device.raw);
        };
        let Some(answer) = predicate.query.predicate() else {
            return record(&self.device.raw);
        };
        let flags = if predicate.is_inverted {
            vk::ConditionalRenderingFlagsEXT::INVERTED
        } else {
            vk::ConditionalRenderingFlagsEXT::empty()
        };
        let condition = vk::ConditionalRenderingBeginInfoEXT::default()
            .buffer(answer)
            .flags(flags);
        let conditions = self.device.conditions.fp();
        unsafe { (conditions.cmd_begin_conditional_rendering_ext)(commands, &raw const condition) };
        record(&self.device.raw);
        unsafe { (conditions.cmd_end_conditional_rendering_ext)(commands) };
    }

    fn begin_capture(&mut self, commands: vk::CommandBuffer) {
        let streams = self.device.streams.fp();
        let mut counters = [vk::Buffer::null(); STREAMS];
        let mut count = 0;
        for (slot, stream) in self.bound.streams.iter_mut().enumerate() {
            let Some(stream) = stream else {
                continue;
            };
            let Some(place) = stream.resource.buffer() else {
                continue;
            };
            let (buffer, at) = (place.raw, place.offset + stream.offset);
            let len = stream.resource.len.saturating_sub(stream.offset);
            unsafe {
                (streams.cmd_bind_transform_feedback_buffers_ext)(
                    commands,
                    slot as u32,
                    1,
                    &raw const buffer,
                    &raw const at,
                    &raw const len,
                );
            }
            count = slot as u32 + 1;
            self.captured[slot] = stream.resource.written_len();
            if std::mem::replace(&mut stream.appends, true) {
                counters[slot] = self.captured[slot];
            }
        }
        let offsets = [0; STREAMS];
        unsafe {
            (streams.cmd_begin_transform_feedback_ext)(
                commands,
                0,
                count,
                counters.as_ptr(),
                offsets.as_ptr(),
            );
        }
        self.captured_count = count;
        self.is_capturing = true;
    }

    pub(in crate::driver) fn end_capture(&mut self, commands: vk::CommandBuffer) {
        if !std::mem::take(&mut self.is_capturing) {
            return;
        }
        let counters = std::mem::take(&mut self.captured);
        let offsets = [0; STREAMS];
        let count = self.captured_count;
        unsafe {
            (self.device.streams.fp().cmd_end_transform_feedback_ext)(
                commands,
                0,
                count,
                counters.as_ptr(),
                offsets.as_ptr(),
            );
        }
    }

    pub(in crate::driver) fn draw_captured(&mut self) -> Result<(), Error> {
        let Some(source) = self.bound.vertices[0] else {
            return Ok(());
        };
        let Some(resource) = source.origin.resource() else {
            return Ok(());
        };
        let counter = resource.written_len();
        let stride = self.bound.strides[0];
        if counter == vk::Buffer::null() || stride == 0 {
            return Ok(());
        }
        let draw = self.device.streams.fp().cmd_draw_indirect_byte_count_ext;
        let offset = source.offset as u32;
        self.draw(Drawn::with(false, resource), |_, commands| unsafe {
            draw(commands, 1, 0, counter, 0, offset, stride);
        })
    }

    pub(in crate::driver) fn draw_indirect(
        &mut self,
        is_indexed: bool,
        arguments: &'static Resource,
        offset: u64,
    ) -> Result<(), Error> {
        let Some(place) = arguments.buffer() else {
            return Ok(());
        };
        let (buffer, offset) = (place.raw, place.offset + offset);
        self.draw(Drawn::with(is_indexed, arguments), |raw, commands| unsafe {
            if is_indexed {
                raw.cmd_draw_indexed_indirect(commands, buffer, offset, 1, 0);
            } else {
                raw.cmd_draw_indirect(commands, buffer, offset, 1, 0);
            }
        })
    }

    pub(in crate::driver) fn dispatch(
        &mut self,
        arguments: Option<&'static Resource>,
        run: impl FnOnce(&ash::Device, vk::CommandBuffer),
    ) -> Result<(), Error> {
        let Some(shader) = self.bound.shader(Stage::Compute).and_then(Shader::made) else {
            return Ok(());
        };
        let uses: SmallVec<[Use<'static>; 8]> = self
            .used_by(Stage::Compute, shader, Dirty::ALL_SETS)
            .chain(arguments.map(|arguments| Use::reading(arguments, Phase::Arguments)))
            .collect();
        let commands = self.use_alone(&uses)?;
        let point = vk::PipelineBindPoint::COMPUTE;
        if let Program::Computation(pipeline) = shader.program {
            unsafe { self.device.raw.cmd_bind_pipeline(commands, point, pipeline) };
        }
        if self.wants_counters {
            self.open_counters(commands)?;
        }
        self.bind_sets(commands, point, &[Stage::Compute])?;
        self.if_wanted(commands, |raw| run(raw, commands));
        Ok(())
    }
}

fn attachment(target: &TargetView, clear: Option<&Clear>) -> vk::RenderingAttachmentInfo<'static> {
    let attachment = vk::RenderingAttachmentInfo::default()
        .image_view(target.view)
        .image_layout(vk::ImageLayout::GENERAL)
        .store_op(vk::AttachmentStoreOp::STORE);
    match clear {
        Some(clear) => attachment
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .clear_value(clear.value),
        None => attachment.load_op(vk::AttachmentLoadOp::LOAD),
    }
}

fn begin_alone(
    raw: &ash::Device,
    commands: vk::CommandBuffer,
    target: &TargetView,
    aspects: vk::ImageAspectFlags,
    clear: Option<&Clear>,
) {
    let targets = [attachment(target, clear)];
    let mut rendering = vk::RenderingInfo::default()
        .render_area(target.extent.into())
        .layer_count(target.layer_count);
    if aspects.contains(vk::ImageAspectFlags::COLOR) {
        rendering = rendering.color_attachments(&targets);
    }
    if aspects.contains(vk::ImageAspectFlags::DEPTH) {
        rendering = rendering.depth_attachment(&targets[0]);
    }
    if aspects.contains(vk::ImageAspectFlags::STENCIL) {
        rendering = rendering.stencil_attachment(&targets[0]);
    }
    unsafe { raw.cmd_begin_rendering(commands, &rendering) };
}
