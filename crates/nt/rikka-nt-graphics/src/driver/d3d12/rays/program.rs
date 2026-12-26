use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ash::vk;
use rikka_nt_shader::{Adaptation, Compiled, Library, Roots, Stage};

use super::subobjects::{Config, Exported, HitGroup};
use crate::driver::d3d12::root::{RootSignature, layout_with};
use crate::driver::stage_flags;
use crate::gpu::{Device, Error, RayCommands};

pub(super) type Identifier = [u8; 32];

#[derive(Debug)]
pub(super) struct Shader {
    library: Arc<Library>,
    function: String,
    pub(super) stage: Stage,
    global: Arc<Roots>,
    record: Option<Arc<Roots>>,
    record_samplers: Vec<vk::Sampler>,
    compiled: OnceLock<Arc<Compiled>>,
}

impl Shader {
    pub(super) fn new(exported: &Exported, global: Option<&RootSignature>) -> Result<Self, Error> {
        let library = &exported.library;
        let missing = Error::Call(vk::Result::ERROR_INITIALIZATION_FAILED);
        let stage = library.stage(&exported.function).ok_or(missing)?;
        let roots = |root: &RootSignature| root.roots(stage);
        Ok(Self {
            library: library.clone(),
            function: exported.function.clone(),
            stage,
            global: exported.global.or(global).map(roots).unwrap_or_default(),
            record: exported.local.map(roots),
            record_samplers: exported
                .local
                .map(|local| local.samplers.clone())
                .unwrap_or_default(),
            compiled: OnceLock::new(),
        })
    }

    pub(super) fn is_alone(&self) -> bool {
        matches!(
            self.stage,
            Stage::RayGeneration | Stage::Miss | Stage::Callable
        )
    }

    pub(super) fn has_samplers(&self) -> bool {
        !self.record_samplers.is_empty()
    }

    fn compile(&self, device: &Device, first_sampler: u32) -> Result<Arc<Compiled>, Error> {
        let mut record = self.record.clone();
        if first_sampler > 0
            && let Some(record) = &mut record
        {
            for sampler in &mut Arc::make_mut(record).samplers {
                sampler.binding += first_sampler;
            }
        }
        let adaptation = Adaptation {
            roots: Some(self.global.clone()),
            record,
            ..Adaptation::default()
        };
        let compiled = self
            .library
            .compile(&self.function, &adaptation, device.processor())
            .inspect_err(|error| tracing::error!(self.function, "failed to translate: {error}"))?;
        crate::driver::dump_shader(&[], &compiled.spirv, self.stage);
        Ok(Arc::new(compiled))
    }

    pub(super) fn compiled(
        &self,
        device: &Device,
        first_sampler: u32,
    ) -> Result<Arc<Compiled>, Error> {
        if self.has_samplers() {
            return self.compile(device, first_sampler);
        }
        if let Some(known) = self.compiled.get() {
            return Ok(known.clone());
        }
        let compiled = self.compile(device, 0)?;
        Ok(self.compiled.get_or_init(|| compiled).clone())
    }
}

#[derive(Debug)]
pub(super) struct Contents<'a> {
    pub(super) shaders: &'a HashMap<String, Arc<Shader>>,
    pub(super) alone: Vec<String>,
    pub(super) groups: Vec<HitGroup>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Stacks {
    pub(super) alone: u32,
    pub(super) closest: u32,
    pub(super) any: u32,
    pub(super) intersection: u32,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) identifier: Box<Identifier>,
    pub(super) stage: Option<Stage>,
    pub(super) stacks: Stacks,
}

#[derive(Debug)]
pub(super) struct Program {
    device: &'static Device,
    pub(super) raw: vk::Pipeline,
    layout: vk::PipelineLayout,
    fixed: vk::DescriptorSetLayout,
    pub(super) has_samplers: bool,
    pub(super) entries: HashMap<String, Entry>,
}

impl Drop for Program {
    fn drop(&mut self) {
        let raw = &self.device.raw;
        unsafe {
            raw.destroy_pipeline(self.raw, None);
            raw.destroy_pipeline_layout(self.layout, None);
            raw.destroy_descriptor_set_layout(self.fixed, None);
        }
    }
}

struct Stages<'a> {
    contents: &'a Contents<'a>,
    samplers: Samplers,
    indices: HashMap<*const Shader, u32>,
    shaders: Vec<(&'a Shader, u32)>,
}

struct Samplers {
    all: Vec<vk::Sampler>,
    known: Vec<(Vec<vk::Sampler>, u32)>,
}

impl Samplers {
    fn first_of(&mut self, wanted: &[vk::Sampler]) -> u32 {
        if wanted.is_empty() {
            return 0;
        }
        if let Some((_, first)) = self.known.iter().find(|(known, _)| known == wanted) {
            return *first;
        }
        let first = self.all.len() as u32;
        self.all.extend(wanted);
        self.known.push((wanted.to_vec(), first));
        first
    }
}

impl<'a> Stages<'a> {
    fn index(&mut self, name: &str) -> u32 {
        let Some(shader) = self.contents.shaders.get(name) else {
            tracing::error!(name, "unknown shader");
            return vk::SHADER_UNUSED_KHR;
        };
        *self.indices.entry(Arc::as_ptr(shader)).or_insert_with(|| {
            let first = self.samplers.first_of(&shader.record_samplers);
            self.shaders.push((shader, first));
            self.shaders.len() as u32 - 1
        })
    }
}

fn group(
    kind: vk::RayTracingShaderGroupTypeKHR,
) -> vk::RayTracingShaderGroupCreateInfoKHR<'static> {
    vk::RayTracingShaderGroupCreateInfoKHR::default()
        .ty(kind)
        .general_shader(vk::SHADER_UNUSED_KHR)
        .closest_hit_shader(vk::SHADER_UNUSED_KHR)
        .any_hit_shader(vk::SHADER_UNUSED_KHR)
        .intersection_shader(vk::SHADER_UNUSED_KHR)
}

impl Program {
    pub(super) fn new(
        device: &'static Device,
        rays: &RayCommands,
        contents: &Contents<'_>,
        parts: &[Arc<Self>],
        config: &Config,
        samplers: &[vk::Sampler],
        is_part: bool,
    ) -> Result<Self, Error> {
        type Kind = vk::RayTracingShaderGroupTypeKHR;
        let mut stages = Stages {
            contents,
            samplers: Samplers {
                all: samplers.to_vec(),
                known: Vec::new(),
            },
            indices: HashMap::new(),
            shaders: Vec::new(),
        };
        let mut groups = Vec::new();
        for name in &contents.alone {
            groups.push(group(Kind::GENERAL).general_shader(stages.index(name)));
        }
        for hit in &contents.groups {
            let mut index = |name: &Option<String>| {
                let name = name.as_deref();
                name.map_or(vk::SHADER_UNUSED_KHR, |name| stages.index(name))
            };
            let kind = if hit.is_procedural {
                Kind::PROCEDURAL_HIT_GROUP
            } else {
                Kind::TRIANGLES_HIT_GROUP
            };
            groups.push(
                group(kind)
                    .closest_hit_shader(index(&hit.closest))
                    .any_hit_shader(index(&hit.any))
                    .intersection_shader(index(&hit.intersection)),
            );
        }
        let Stages {
            samplers, shaders, ..
        } = stages;
        let compiled = shaders
            .iter()
            .map(|(shader, first)| shader.compiled(device, *first))
            .collect::<Result<Vec<_>, _>>()?;
        let (layout, fixed) = layout_with(device, &samplers.all)?;
        let mut program = Self {
            device,
            raw: vk::Pipeline::null(),
            layout,
            fixed,
            has_samplers: !samplers.all.is_empty(),
            entries: HashMap::new(),
        };
        let modules = compiled
            .iter()
            .map(|compiled| device.module(&compiled.spirv))
            .collect::<Result<Vec<_>, _>>()?;
        let stages: Vec<_> = shaders
            .iter()
            .zip(&modules)
            .map(|((shader, _), module)| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(stage_flags(shader.stage))
                    .module(*module)
                    .name(c"main")
            })
            .collect();
        let made = program.link(rays, &stages, &groups, parts, config, is_part);
        for module in modules {
            unsafe { device.raw.destroy_shader_module(module, None) };
        }
        program.raw = made?;
        program.name(rays, contents)?;
        for part in parts {
            for (name, entry) in &part.entries {
                program.entries.insert(name.clone(), entry.clone());
            }
        }
        Ok(program)
    }

    fn link(
        &self,
        rays: &RayCommands,
        stages: &[vk::PipelineShaderStageCreateInfo<'_>],
        groups: &[vk::RayTracingShaderGroupCreateInfoKHR<'_>],
        parts: &[Arc<Self>],
        config: &Config,
        is_part: bool,
    ) -> Result<vk::Pipeline, Error> {
        const SKIPS_TRIANGLES: u32 = 0x100;
        const SKIPS_BOXES: u32 = 0x200;
        const LEAST_DEPTH: u32 = 1;
        let libraries: Vec<_> = parts.iter().map(|part| part.raw).collect();
        let libraries = vk::PipelineLibraryCreateInfoKHR::default().libraries(&libraries);
        let interface = vk::RayTracingPipelineInterfaceCreateInfoKHR::default()
            .max_pipeline_ray_payload_size(config.payload_len.unwrap_or_default())
            .max_pipeline_ray_hit_attribute_size(config.attribute_len);
        let dynamic = [vk::DynamicState::RAY_TRACING_PIPELINE_STACK_SIZE_KHR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let mut flags = vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT;
        if is_part {
            flags |= vk::PipelineCreateFlags::LIBRARY_KHR;
        }
        if config.flags & SKIPS_TRIANGLES != 0 {
            flags |= vk::PipelineCreateFlags::RAY_TRACING_SKIP_TRIANGLES_KHR;
        }
        if config.flags & SKIPS_BOXES != 0 {
            flags |= vk::PipelineCreateFlags::RAY_TRACING_SKIP_AABBS_KHR;
        }
        let depth = config.depth.unwrap_or(LEAST_DEPTH).max(LEAST_DEPTH);
        let information = vk::RayTracingPipelineCreateInfoKHR::default()
            .flags(flags)
            .stages(stages)
            .groups(groups)
            .max_pipeline_ray_recursion_depth(depth)
            .library_info(&libraries)
            .library_interface(&interface)
            .dynamic_state(&dynamic)
            .layout(self.layout);
        let made = unsafe {
            rays.pipelines.create_ray_tracing_pipelines(
                vk::DeferredOperationKHR::null(),
                vk::PipelineCache::null(),
                &[information],
                None,
            )
        };
        Ok(made.map_err(|(_, error)| error)?[0])
    }

    fn name(&mut self, rays: &RayCommands, contents: &Contents<'_>) -> Result<(), Error> {
        type Part = vk::ShaderGroupShaderKHR;
        let count = contents.alone.len() + contents.groups.len();
        if count == 0 {
            return Ok(());
        }
        let handles = unsafe {
            rays.pipelines.get_ray_tracing_shader_group_handles(
                self.raw,
                0,
                count as u32,
                count * size_of::<Identifier>(),
            )?
        };
        let stack = |group: usize, part: Part| unsafe {
            rays.pipelines
                .get_ray_tracing_shader_group_stack_size(self.raw, group as u32, part)
                as u32
        };
        let (handles, _) = handles.as_chunks();
        for (index, name) in contents.alone.iter().enumerate() {
            let Some(shader) = contents.shaders.get(name) else {
                continue;
            };
            let entry = Entry {
                identifier: Box::new(handles[index]),
                stage: Some(shader.stage),
                stacks: Stacks {
                    alone: stack(index, Part::GENERAL),
                    ..Stacks::default()
                },
            };
            let all = contents.shaders.iter();
            for (name, _) in all.filter(|(_, other)| Arc::ptr_eq(shader, other)) {
                self.entries.insert(name.clone(), entry.clone());
            }
        }
        for (index, hit) in (contents.alone.len()..).zip(&contents.groups) {
            let of =
                |name: &Option<String>, part: Part| name.as_ref().map_or(0, |_| stack(index, part));
            let entry = Entry {
                identifier: Box::new(handles[index]),
                stage: None,
                stacks: Stacks {
                    alone: 0,
                    closest: of(&hit.closest, Part::CLOSEST_HIT),
                    any: of(&hit.any, Part::ANY_HIT),
                    intersection: of(&hit.intersection, Part::INTERSECTION),
                },
            };
            self.entries.insert(hit.name.clone(), entry);
        }
        Ok(())
    }

    pub(super) fn sampler_layout(&self) -> Option<vk::PipelineLayout> {
        self.has_samplers.then_some(self.layout)
    }

    pub(super) fn stack_len(&self, depth: u32) -> u32 {
        let most = |stage: Stage| {
            let entries = self.entries.values();
            entries
                .filter(|entry| entry.stage == Some(stage))
                .map(|entry| entry.stacks.alone)
                .max()
                .unwrap_or_default()
        };
        let groups = || self.entries.values().map(|entry| entry.stacks);
        let closest = groups()
            .map(|stacks| stacks.closest)
            .max()
            .unwrap_or_default();
        let hits = groups().map(|stacks| stacks.any + stacks.intersection);
        let hits = hits.max().unwrap_or_default();
        let shading = closest.max(most(Stage::Miss));
        most(Stage::RayGeneration)
            + depth.min(1) * shading.max(hits)
            + depth.saturating_sub(1) * shading
            + 2 * most(Stage::Callable)
    }
}
