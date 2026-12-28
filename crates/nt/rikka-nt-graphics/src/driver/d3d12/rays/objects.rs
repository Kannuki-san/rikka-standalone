use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use ash::vk;
use rikka_nt_kernel::subsystem::{Argument as _, User};

use super::program::{Contents, Program, Shader};
use super::subobjects::{Config, CreateObject, Described, HitGroup, Taken};
use crate::driver::d3d12::device::Owner;
use crate::driver::d3d12::list::{ListSlot, record};
use crate::driver::d3d12::pipeline::Pipeline;
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::gpu::{Device, Error, RayCommands, SamplerKey};
use crate::kmt::structures;

structures! {
    AddToObject {
        create: CreateObject,
        grows_from: u64,
    }
    DispatchRays {
        generation: u64,
        generation_len: u64,
        misses: Table,
        hits: Table,
        callables: Table,
        extent: [u32; 3],
        end: u32,
    }
    Table {
        start: u64,
        len: u64,
        stride: u64,
    }
}

#[derive(Debug)]
pub(in crate::driver::d3d12) struct StateObject {
    shaders: HashMap<String, Arc<Shader>>,
    loose: Vec<String>,
    loose_groups: Vec<HitGroup>,
    parts: Vec<Arc<Program>>,
    renamed: Vec<(String, String)>,
    config: Config,
    samplers: Vec<SamplerKey>,
    program: Option<Arc<Program>>,
    pipeline: Option<Pipeline>,
}

impl StateObject {
    fn new(
        device: &'static Device,
        mut described: Described,
        grows_from: Option<&'static Self>,
    ) -> Result<Self, Error> {
        let rays = device.rays.as_ref().ok_or(Error::NoGpu)?;
        described.taken.extend(grows_from.map(|object| Taken {
            object,
            names: Vec::new(),
        }));
        let mut object = Self {
            shaders: HashMap::new(),
            loose: Vec::new(),
            loose_groups: std::mem::take(&mut described.groups),
            parts: Vec::new(),
            renamed: Vec::new(),
            config: described.config,
            samplers: Vec::new(),
            program: None,
            pipeline: None,
        };
        let mut global = described.global;
        for exported in &described.shaders {
            global = global.or(exported.global);
        }
        if let Some(global) = global {
            object.samplers.clone_from(&global.samplers);
        }
        for exported in &described.shaders {
            let shader = Arc::new(Shader::new(exported, global)?);
            if shader.is_alone() {
                object.loose.push(exported.names[0].clone());
            }
            for name in &exported.names {
                object.shaders.insert(name.clone(), shader.clone());
            }
        }
        for taken in &described.taken {
            object.take(taken);
        }
        let is_complete = object.config.payload_len.is_some()
            && object.config.depth.is_some()
            && global.is_some()
            && !object.shaders.values().any(|shader| shader.has_samplers());
        let is_part = described.is_collection || described.allows_additions;
        let has_loose = !object.loose.is_empty() || !object.loose_groups.is_empty();
        if is_part && is_complete && has_loose {
            let part = object.program(device, rays, &[], true)?;
            object.parts.push(Arc::new(part));
            object.loose.clear();
            object.loose_groups.clear();
        }
        if !described.is_collection {
            let program = object.program(device, rays, &object.parts, false)?;
            let depth = object.config.depth.unwrap_or_default();
            object.pipeline = Some(Pipeline {
                raw: program.raw,
                point: vk::PipelineBindPoint::RAY_TRACING_KHR,
                cuts_strips: false,
                has_captures: false,
                has_vertices: false,
                depth_bias: [0.0; 3],
                depth_format: None,
                layout: program.sampler_layout(),
                stack: Some(AtomicU32::new(program.stack_len(depth))),
            });
            object.program = Some(Arc::new(program));
        }
        Ok(object)
    }

    fn program(
        &self,
        device: &'static Device,
        rays: &RayCommands,
        parts: &[Arc<Program>],
        is_part: bool,
    ) -> Result<Program, Error> {
        let contents = Contents {
            shaders: &self.shaders,
            alone: self.loose.clone(),
            groups: self.loose_groups.clone(),
        };
        let mut program = Program::new(
            device,
            rays,
            &contents,
            parts,
            &self.config,
            &self.samplers,
            is_part,
        )?;
        for (new, old) in &self.renamed {
            if let Some(entry) = program.entries.get(old).cloned() {
                program.entries.insert(new.clone(), entry);
            }
        }
        Ok(program)
    }

    fn take(&mut self, taken: &Taken) {
        let from = taken.object;
        self.config.complete(&from.config);
        if self.samplers.is_empty() {
            self.samplers.clone_from(&from.samplers);
        }
        self.parts.extend(from.parts.iter().cloned());
        self.renamed.extend(from.renamed.iter().cloned());
        self.renamed.extend(taken.names.iter().cloned());
        let names = |known: &str| -> Vec<String> {
            if taken.names.is_empty() {
                return vec![known.to_owned()];
            }
            let renamed = taken.names.iter().filter(|(_, old)| old == known);
            renamed.map(|(new, _)| new.clone()).collect()
        };
        for (known, shader) in &from.shaders {
            for name in names(known) {
                self.shaders.insert(name, shader.clone());
            }
            self.shaders
                .entry(known.clone())
                .or_insert_with(|| shader.clone());
        }
        self.loose
            .extend(from.loose.iter().flat_map(|known| names(known)));
        for group in &from.loose_groups {
            for name in names(&group.name) {
                self.loose_groups.push(HitGroup {
                    name,
                    ..group.clone()
                });
            }
        }
    }
}

fn make(
    owner: Owner,
    slot: Slot<StateObject>,
    read: impl FnOnce() -> Result<(Described, Option<&'static StateObject>), Error>,
) -> u32 {
    let made = || -> Result<(), Error> {
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let (described, grows_from) = read()?;
        let object = StateObject::new(device, described, grows_from)?;
        Ok(slot.put(Some(Box::new(object)))?)
    };
    result::made(made())
}

pub(in crate::driver::d3d12) fn create(
    owner: Owner,
    request: User<CreateObject>,
    slot: Slot<StateObject>,
    _runtime: u64,
) -> u32 {
    make(owner, slot, || {
        Ok((Described::read(&request.read()?)?, None))
    })
}

pub(in crate::driver::d3d12) fn add(
    owner: Owner,
    request: User<AddToObject>,
    slot: Slot<StateObject>,
    _runtime: u64,
) -> u32 {
    make(owner, slot, || {
        let asked = request.read()?;
        let grows_from = Slot::from_raw(asked.grows_from).get();
        Ok((Described::read(&asked.create)?, grows_from))
    })
}

pub(in crate::driver::d3d12) fn destroy(_owner: Owner, slot: Slot<StateObject>) {
    slot.take();
}

pub(in crate::driver::d3d12) fn identifier(slot: Slot<StateObject>, name: User<u16>) -> u64 {
    let find = || {
        let program = slot.get()?.program.as_ref()?;
        let entry = program.entries.get(&name.read_text().ok()?)?;
        Some(std::ptr::from_ref(&*entry.identifier) as u64)
    };
    find().unwrap_or_default()
}

pub(in crate::driver::d3d12) fn shader_stack(slot: Slot<StateObject>, name: User<u16>) -> u32 {
    const UNKNOWN: u32 = u32::MAX;
    let find = || {
        let program = slot.get()?.program.as_ref()?;
        let name = name.read_text().ok()?;
        if let Some(entry) = program.entries.get(&name) {
            return entry.stage.map(|_| entry.stacks.alone);
        }
        let (group, part) = name.rsplit_once("::")?;
        let stacks = program.entries.get(group)?.stacks;
        match part {
            "closesthit" => Some(stacks.closest),
            "anyhit" => Some(stacks.any),
            "intersection" => Some(stacks.intersection),
            _ => None,
        }
    };
    find().unwrap_or(UNKNOWN)
}

fn stack_of(slot: Slot<StateObject>) -> Option<&'static AtomicU32> {
    slot.get()?.pipeline.as_ref()?.stack.as_ref()
}

pub(in crate::driver::d3d12) fn stack(slot: Slot<StateObject>) -> u32 {
    stack_of(slot).map_or(0, |stack| stack.load(Ordering::Relaxed))
}

pub(in crate::driver::d3d12) fn set_stack(slot: Slot<StateObject>, len: u32) {
    if let Some(stack) = stack_of(slot) {
        stack.store(len, Ordering::Relaxed);
    }
}

pub(in crate::driver::d3d12) fn set_state(list: ListSlot, slot: Slot<StateObject>) {
    let pipeline = slot.get().and_then(|object| object.pipeline.as_ref());
    record(list, move |recording| {
        recording.bind(pipeline);
        Ok(())
    });
}

impl Table {
    fn region(self) -> vk::StridedDeviceAddressRegionKHR {
        vk::StridedDeviceAddressRegionKHR {
            device_address: self.start,
            stride: self.stride,
            size: self.len,
        }
    }
}

pub(in crate::driver::d3d12) fn dispatch(list: ListSlot, request: User<DispatchRays>) {
    let Ok(asked) = request.read() else {
        return;
    };
    let generation = Table {
        start: asked.generation,
        len: asked.generation_len,
        stride: asked.generation_len,
    };
    let tables = [generation, asked.misses, asked.hits, asked.callables].map(Table::region);
    let [width, height, depth] = asked.extent;
    record(list, move |recording| {
        recording.trace(|rays, commands| {
            let [generation, misses, hits, callables] = &tables;
            unsafe {
                rays.pipelines.cmd_trace_rays(
                    commands, generation, misses, hits, callables, width, height, depth,
                );
            }
        });
        Ok(())
    });
}
