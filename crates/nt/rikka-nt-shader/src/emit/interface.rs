use std::collections::{BTreeMap, BTreeSet};

use super::Emitter;
use super::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, decoration, op, storage};
use crate::{Component, Element, Error, PrimitiveSource, Result, Stage};

mod system {
    pub(crate) const NONE: u32 = 0;
    pub(crate) const POSITION: u32 = 1;
    pub(crate) const CLIP_DISTANCE: u32 = 2;
    pub(crate) const CULL_DISTANCE: u32 = 3;
    pub(crate) const LAYER: u32 = 4;
    pub(crate) const VIEWPORT: u32 = 5;
    pub(crate) const VERTEX: u32 = 6;
    pub(crate) const PRIMITIVE: u32 = 7;
    pub(crate) const INSTANCE: u32 = 8;
    pub(crate) const FRONT_FACE: u32 = 9;
    pub(crate) const SAMPLE: u32 = 10;
    pub(crate) const FIRST_FACTOR: u32 = 11;
    pub(crate) const LAST_FACTOR: u32 = 22;
}

pub(crate) const SHADING_RATE: u32 = 64;

const REGISTERS: u32 = 32;
const MOST_CONTROL_POINTS: u32 = 32;
const CORNERS: u32 = 3;

#[derive(Debug, Default)]
pub(crate) struct Ports {
    pub(crate) inputs_array: Id,
    pub(crate) outputs_array: Id,
    pub(crate) patch_array: Id,
    pub(crate) depth: Id,
    pub(crate) coverage: Id,
    pub(crate) stencil: Id,
    pub(crate) phase_instance: Id,
    pub(crate) has_invocations: bool,
    pub(crate) interpolations: BTreeMap<u32, u32>,
    primitive: BTreeMap<u32, Id>,
    pub(crate) per_vertex: BTreeSet<u32>,
    built_ins: BTreeMap<(u32, u32), Id>,
    inputs: BTreeMap<u32, Port>,
    outputs: BTreeMap<u32, Port>,
    patch: BTreeMap<u32, Port>,
    streams: Vec<(usize, Id)>,
    has_depth: bool,
    has_coverage: bool,
    has_stencil: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum PixelOutput {
    Depth(DepthChange),
    Coverage,
    Stencil,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum DepthChange {
    Any,
    Further,
    Nearer,
}

#[derive(Clone, Copy, Debug)]
struct Port {
    variable: Id,
    kind: Kind,
}

fn kind_of(component: Component) -> Kind {
    match component {
        Component::Unsigned => Kind::Unsigned,
        Component::Signed => Kind::Signed,
        Component::Float => Kind::Float,
    }
}

fn places(mask: u8) -> Vec<usize> {
    (0..4).filter(|place| mask & 1 << place != 0).collect()
}

fn plain_registers(elements: &[Element], is_inside: bool) -> BTreeMap<u32, Component> {
    let is_plain = |element: &&Element| match element.system_value {
        system::NONE => true,
        system::CLIP_DISTANCE | system::CULL_DISTANCE | system::LAYER | system::VIEWPORT => {
            is_inside
        }
        _ => false,
    };
    elements
        .iter()
        .filter(|element| is_plain(element) && element.register < REGISTERS)
        .map(|element| (element.register, element.component))
        .collect()
}

fn distances(elements: &[Element], wanted: u32) -> Vec<(u32, usize)> {
    let mut found: Vec<(u32, usize)> = elements
        .iter()
        .filter(|element| element.system_value == wanted)
        .flat_map(|element| {
            places(element.mask)
                .into_iter()
                .map(move |place| (element.register, place))
        })
        .collect();
    found.sort_unstable();
    found
}

impl Emitter<'_> {
    pub(crate) fn inner_coverage(&mut self) -> Id {
        self.build.capability(capability::FULLY_COVERED);
        let variable = self.built_in_input(built_in::FULLY_COVERED, Kind::Bool, 1);
        let is_covered = self.load_pointer(variable, Kind::Bool, 1).id;
        let (one, zero) = (self.number(1), self.number(0));
        self.compute(op::SELECT, Kind::Unsigned, 1, &[is_covered, one, zero])
            .id
    }

    pub(crate) fn built_in_input(&mut self, name: u32, kind: Kind, count: usize) -> Id {
        let kind = self.kind(kind, count);
        self.built_in(name, kind, storage::INPUT)
    }

    pub(crate) fn built_in(&mut self, name: u32, kind: Id, class: u32) -> Id {
        if let Some(known) = self.ports.built_ins.get(&(class, name)) {
            return *known;
        }
        let needed = match name {
            built_in::PRIMITIVE_ID | built_in::LAYER | built_in::VIEWPORT_INDEX
                if self.stage == Stage::Mesh =>
            {
                None
            }
            built_in::PRIMITIVE_ID if self.is_pixel() => Some(capability::GEOMETRY),
            built_in::PRIMITIVE_SHADING_RATE | built_in::SHADING_RATE => {
                Some(capability::SHADING_RATE)
            }
            built_in::SAMPLE_ID => Some(capability::SAMPLE_RATE_SHADING),
            built_in::CLIP_DISTANCE => Some(capability::CLIP_DISTANCE),
            built_in::CULL_DISTANCE => Some(capability::CULL_DISTANCE),
            built_in::BASE_VERTEX | built_in::BASE_INSTANCE => Some(capability::DRAW_PARAMETERS),
            built_in::LAYER if self.is_pixel() => Some(capability::GEOMETRY),
            built_in::LAYER if self.stage != Stage::Geometry => Some(capability::SHADER_LAYER),
            built_in::VIEWPORT_INDEX if matches!(self.stage, Stage::Geometry | Stage::Pixel) => {
                Some(capability::MULTI_VIEWPORT)
            }
            built_in::VIEWPORT_INDEX => Some(capability::SHADER_VIEWPORT_INDEX),
            built_in::BARYCENTRICS | built_in::BARYCENTRICS_ON_SCREEN => {
                Some(capability::BARYCENTRICS)
            }
            _ => None,
        };
        if let Some(needed) = needed {
            self.build.capability(needed);
        }
        let variable = self.build.global(kind, class);
        self.build.decorate(variable, decoration::BUILT_IN, &[name]);
        let is_integer = matches!(
            name,
            built_in::PRIMITIVE_ID
                | built_in::SAMPLE_ID
                | built_in::SAMPLE_MASK
                | built_in::LAYER
                | built_in::VIEWPORT_INDEX
                | built_in::SHADING_RATE
                | built_in::SUBGROUP_SIZE
                | built_in::SUBGROUP_INVOCATION
        );
        if is_integer && self.is_pixel() && class == storage::INPUT {
            self.build.decorate(variable, decoration::FLAT, &[]);
        }
        self.ports.built_ins.insert((class, name), variable);
        variable
    }

    pub(crate) fn sample_mask(&mut self, class: u32) -> Id {
        let (scalar, one) = (self.kind(Kind::Signed, 1), self.number(1));
        let array = self.build.kind(op::TYPE_ARRAY, &[scalar, one]);
        self.built_in(built_in::SAMPLE_MASK, array, class)
    }

    fn registers_array(&mut self) -> Id {
        let (vector, len) = (self.float(4), self.number(REGISTERS));
        self.build.kind(op::TYPE_ARRAY, &[vector, len])
    }

    fn located(&mut self, kind: Id, class: u32, location: u32) -> Id {
        let variable = self.build.global(kind, class);
        self.build
            .decorate(variable, decoration::LOCATION, &[location]);
        variable
    }

    fn input_points(&self) -> Option<u32> {
        match self.stage {
            Stage::Geometry => Some(self.tessellation.input_points),
            Stage::Hull | Stage::Domain => Some(MOST_CONTROL_POINTS),
            _ => None,
        }
    }

    fn patch_location(&self) -> u32 {
        let points = if self.stage == Stage::Hull {
            &self.interface.outputs
        } else {
            &self.interface.inputs
        };
        points
            .iter()
            .map(|element| element.register + 1)
            .max()
            .unwrap_or_default()
    }

    pub(crate) fn declare_ports(&mut self) -> Result<()> {
        let array = self.registers_array();
        self.ports.inputs_array = self.build.global(array, storage::PRIVATE);
        self.ports.outputs_array = self.build.global(array, storage::PRIVATE);
        self.ports.patch_array = self.build.global(array, storage::PRIVATE);
        let (real, whole) = (self.float(1), self.unsigned(1));
        self.ports.depth = self.build.local(real);
        self.ports.coverage = self.build.local(real);
        self.ports.stencil = self.build.local(real);
        self.ports.phase_instance = self.build.local(whole);
        self.declare_inputs()?;
        self.declare_outputs()?;
        self.load_inputs()
    }

    fn vertex_inputs(&self) -> Vec<Element> {
        let of_primitives = &self.adaptation.primitive_inputs;
        let is_of_vertices = |element: &&Element| {
            !of_primitives
                .iter()
                .any(|input| (input.register, input.mask) == (element.register, element.mask))
        };
        let inputs = self.interface.inputs.iter();
        inputs.filter(is_of_vertices).copied().collect()
    }

    fn load_primitive_inputs(&mut self) {
        let adaptation = self.adaptation;
        for input in &adaptation.primitive_inputs {
            let PrimitiveSource::Location {
                location,
                component,
            } = input.source
            else {
                continue;
            };
            let variable = match self.ports.primitive.get(&location) {
                Some(known) => *known,
                None => {
                    self.build.capability(capability::MESHES);
                    let register = self.float(4);
                    let variable = self.located(register, storage::INPUT, location);
                    self.build
                        .decorate(variable, decoration::PER_PRIMITIVE, &[]);
                    self.ports.primitive.insert(location, variable);
                    variable
                }
            };
            let whole = self.load_pointer(variable, Kind::Float, 4);
            let count = places(input.mask).len();
            let from: Vec<usize> = (0..count).map(|place| place + component as usize).collect();
            let value = self.pick(whole, &from);
            self.put(self.ports.inputs_array, input.register, input.mask, value);
        }
    }

    fn declare_inputs(&mut self) -> Result<()> {
        let points = self.input_points();
        let inputs = self.vertex_inputs();
        for (register, component) in plain_registers(&inputs, points.is_some()) {
            let kind = if self.stage == Stage::Vertex {
                kind_of(component)
            } else {
                Kind::Float
            };
            let mut shape = self.kind(kind, 4);
            if let Some(points) = points {
                let len = self.number(points.max(1));
                shape = self.build.kind(op::TYPE_ARRAY, &[shape, len]);
            }
            let is_per_vertex = self.ports.per_vertex.contains(&register);
            if is_per_vertex {
                let len = self.number(CORNERS);
                shape = self.build.kind(op::TYPE_ARRAY, &[shape, len]);
            }
            let variable = self.located(shape, storage::INPUT, register);
            if is_per_vertex {
                self.build.capability(capability::BARYCENTRICS);
                self.build.decorate(variable, decoration::PER_VERTEX, &[]);
            } else if self.is_pixel() {
                self.interpolate(variable, register, component);
            }
            self.ports.inputs.insert(register, Port { variable, kind });
        }
        if self.stage == Stage::Domain {
            let first = self.patch_location();
            for register in plain_registers(&self.interface.patch, false).into_keys() {
                let kind = self.float(4);
                let variable = self.located(kind, storage::INPUT, first + register);
                self.build.decorate(variable, decoration::PATCH, &[]);
                let port = Port {
                    variable,
                    kind: Kind::Float,
                };
                self.ports.patch.insert(register, port);
            }
        }
        Ok(())
    }

    fn interpolate(&mut self, variable: Id, register: u32, component: Component) {
        const CONSTANT: u32 = 1;
        const CENTROID: u32 = 3;
        const FLAT_ON_SCREEN: u32 = 4;
        const FLAT_ON_SCREEN_CENTROID: u32 = 5;
        const SAMPLE: u32 = 6;
        const FLAT_ON_SCREEN_SAMPLE: u32 = 7;
        let mode = self.ports.interpolations.get(&register).copied();
        let decorations: &[u32] = match mode.unwrap_or_default() {
            CONSTANT => &[decoration::FLAT],
            _ if component != Component::Float => &[decoration::FLAT],
            CENTROID => &[decoration::CENTROID],
            FLAT_ON_SCREEN => &[decoration::NO_PERSPECTIVE],
            FLAT_ON_SCREEN_CENTROID => &[decoration::NO_PERSPECTIVE, decoration::CENTROID],
            SAMPLE => &[decoration::SAMPLE],
            FLAT_ON_SCREEN_SAMPLE => &[decoration::NO_PERSPECTIVE, decoration::SAMPLE],
            _ => &[],
        };
        for decoration in decorations {
            if *decoration == decoration::SAMPLE {
                self.build.capability(capability::SAMPLE_RATE_SHADING);
            }
            self.build.decorate(variable, *decoration, &[]);
        }
    }

    fn declare_outputs(&mut self) -> Result<()> {
        let is_hull = self.stage == Stage::Hull;
        let is_inside = matches!(self.stage, Stage::Vertex | Stage::Hull | Stage::Domain);
        for (register, component) in plain_registers(&self.interface.outputs, is_inside) {
            let kind = if self.is_pixel() {
                let targets = &self.adaptation.targets;
                kind_of(targets.get(register as usize).copied().unwrap_or(component))
            } else {
                Kind::Float
            };
            let is_second = self.is_pixel() && self.adaptation.has_second_color && register == 1;
            let mut shape = self.kind(kind, 4);
            if is_hull {
                let len = self.number(self.tessellation.output_points.max(1));
                shape = self.build.kind(op::TYPE_ARRAY, &[shape, len]);
            }
            let location = if is_second { 0 } else { register };
            let variable = self.located(shape, storage::OUTPUT, location);
            if is_second {
                self.build.decorate(variable, decoration::INDEX, &[1]);
            }
            self.ports.outputs.insert(register, Port { variable, kind });
        }
        if is_hull {
            let first = self.patch_location();
            for register in plain_registers(&self.interface.patch, false).into_keys() {
                let kind = self.float(4);
                let variable = self.located(kind, storage::OUTPUT, first + register);
                self.build.decorate(variable, decoration::PATCH, &[]);
                let port = Port {
                    variable,
                    kind: Kind::Float,
                };
                self.ports.patch.insert(register, port);
            }
            self.build.capability(capability::TESSELLATION);
        }
        match self.stage {
            Stage::Geometry => {
                const INVOCATIONS: u32 = 0;
                self.build.capability(capability::GEOMETRY);
                if !self.ports.has_invocations {
                    self.build.mode(&[INVOCATIONS, 1]);
                }
            }
            Stage::Domain => self.build.capability(capability::TESSELLATION),
            Stage::Pixel => {
                const ORIGIN_UPPER_LEFT: u32 = 7;
                self.build.mode(&[ORIGIN_UPPER_LEFT]);
            }
            _ => {}
        }
        self.declare_streams();
        Ok(())
    }

    fn declare_streams(&mut self) {
        const CAPTURES: u32 = 11;
        if self.adaptation.streams.is_empty() {
            return;
        }
        self.build.capability(capability::TRANSFORM_FEEDBACK);
        self.build.mode(&[CAPTURES]);
        if self
            .adaptation
            .streams
            .iter()
            .any(|output| output.stream != 0)
        {
            self.build.capability(capability::GEOMETRY_STREAMS);
        }
        let first = self
            .interface
            .outputs
            .iter()
            .map(|element| element.register + 1)
            .max()
            .unwrap_or_default();
        for (index, output) in self.adaptation.streams.iter().enumerate() {
            let kind = self.kind(Kind::Float, output.mask.count_ones().max(1) as usize);
            let variable = self.located(kind, storage::OUTPUT, first + index as u32);
            for (decoration, value) in [
                (decoration::TRANSFORM_BUFFER, output.buffer),
                (decoration::TRANSFORM_STRIDE, output.stride),
                (decoration::OFFSET, output.offset),
            ] {
                self.build.decorate(variable, decoration, &[value]);
            }
            if output.stream != 0 {
                self.build
                    .decorate(variable, decoration::STREAM, &[output.stream]);
            }
            self.ports.streams.push((index, variable));
        }
    }

    fn put(&mut self, array: Id, register: u32, mask: u8, value: Value) {
        let vector = self.float(4);
        let index = self.number(register);
        let pointer = self.chain(storage::PRIVATE, vector, array, &[index]);
        let value = self.cast(value, Kind::Float);
        let places = places(mask);
        if places.len() == 4 && value.count == 4 {
            self.build.emit(op::STORE, &[pointer, value.id]);
            return;
        }
        let scalar = self.float(1);
        for (from, place) in places.into_iter().enumerate() {
            let one = self.pick(value, &[from.min(value.count - 1)]);
            let place = self.number(place as u32);
            let at = self.chain(storage::PRIVATE, scalar, array, &[index, place]);
            self.build.emit(op::STORE, &[at, one.id]);
        }
    }

    fn load_inputs(&mut self) -> Result<()> {
        if self.input_points().is_none() {
            let ports: Vec<(u32, Port)> = self
                .ports
                .inputs
                .iter()
                .map(|(at, port)| (*at, *port))
                .collect();
            for (register, port) in ports {
                let value = if self.ports.per_vertex.contains(&register) {
                    let first = self.number(0);
                    self.load_vertex(first, register, false)?
                } else {
                    self.load_pointer(port.variable, port.kind, 4)
                };
                self.put(self.ports.inputs_array, register, 0xf, value);
            }
            self.load_primitive_inputs();
            let elements = self.interface.inputs.clone();
            for element in &elements {
                if let Some(value) = self.system_input(element)? {
                    self.put(
                        self.ports.inputs_array,
                        element.register,
                        element.mask,
                        value,
                    );
                }
            }
            for (wanted, name) in [
                (system::CLIP_DISTANCE, built_in::CLIP_DISTANCE),
                (system::CULL_DISTANCE, built_in::CULL_DISTANCE),
            ] {
                let parts = distances(&elements, wanted);
                if parts.is_empty() {
                    continue;
                }
                let variable = self.distance_array(name, parts.len(), storage::INPUT);
                let scalar = self.float(1);
                for (index, (register, place)) in parts.into_iter().enumerate() {
                    let index = self.number(index as u32);
                    let at = self.chain(storage::INPUT, scalar, variable, &[index]);
                    let value = self.load_pointer(at, Kind::Float, 1);
                    self.put(self.ports.inputs_array, register, 1 << place, value);
                }
            }
        }
        if self.stage == Stage::Domain {
            let ports: Vec<(u32, Port)> = self
                .ports
                .patch
                .iter()
                .map(|(at, port)| (*at, *port))
                .collect();
            for (register, port) in ports {
                let value = self.load_pointer(port.variable, Kind::Float, 4);
                self.put(self.ports.patch_array, register, 0xf, value);
            }
        }
        Ok(())
    }

    fn system_input(&mut self, element: &Element) -> Result<Option<Value>> {
        let own = |this: &mut Self, name: u32| {
            let variable = this.built_in_input(name, Kind::Unsigned, 1);
            this.load_pointer(variable, Kind::Unsigned, 1)
        };
        Ok(Some(match element.system_value {
            system::POSITION if self.is_pixel() => {
                let variable = self.built_in_input(built_in::FRAG_COORD, Kind::Float, 4);
                let place = self.load_pointer(variable, Kind::Float, 4);
                let depth = self.pick(place, &[3]);
                let one = self.real(1.0);
                let depth = self.compute(op::F_DIV, Kind::Float, 1, &[one, depth.id]);
                let place = self.compute(
                    op::COMPOSITE_INSERT,
                    Kind::Float,
                    4,
                    &[depth.id, place.id, 3],
                );
                self.pick(place, &places(element.mask))
            }
            system::VERTEX | system::INSTANCE => {
                let (name, base) = if element.system_value == system::VERTEX {
                    (built_in::VERTEX_INDEX, built_in::BASE_VERTEX)
                } else {
                    (built_in::INSTANCE_INDEX, built_in::BASE_INSTANCE)
                };
                let (index, base) = (own(self, name), own(self, base));
                self.compute(op::I_SUB, Kind::Unsigned, 1, &[index.id, base.id])
            }
            system::PRIMITIVE => own(self, built_in::PRIMITIVE_ID),
            system::SAMPLE => own(self, built_in::SAMPLE_ID),
            system::LAYER if self.is_pixel() => own(self, built_in::LAYER),
            system::VIEWPORT if self.is_pixel() => own(self, built_in::VIEWPORT_INDEX),
            SHADING_RATE if self.is_pixel() => own(self, built_in::SHADING_RATE),
            system::FRONT_FACE => {
                let variable = self.built_in_input(built_in::FRONT_FACING, Kind::Bool, 1);
                let is_front = self.load_pointer(variable, Kind::Bool, 1);
                self.mask(is_front)
            }
            _ => return Ok(None),
        }))
    }

    fn distance_array(&mut self, name: u32, len: usize, class: u32) -> Id {
        let (scalar, len) = (self.float(1), self.number(len as u32));
        let array = self.build.kind(op::TYPE_ARRAY, &[scalar, len]);
        self.built_in(name, array, class)
    }

    fn meaning(&self, register: u32, elements: &[Element]) -> u32 {
        elements
            .iter()
            .find(|element| element.register == register && element.system_value != system::NONE)
            .map_or(system::NONE, |element| element.system_value)
    }

    pub(crate) fn load_vertex(
        &mut self,
        vertex: Id,
        register: u32,
        is_output: bool,
    ) -> Result<Value> {
        let (elements, class) = if is_output {
            (&self.interface.outputs, storage::OUTPUT)
        } else {
            (&self.interface.inputs, storage::INPUT)
        };
        let vector = self.float(4);
        if self.meaning(register, elements) == system::POSITION {
            let variable = self.position_array(class);
            let at = self.chain(class, vector, variable, &[vertex]);
            return Ok(self.load_pointer(at, Kind::Float, 4));
        }
        let ports = if is_output {
            &self.ports.outputs
        } else {
            &self.ports.inputs
        };
        let Some(port) = ports.get(&register).copied() else {
            return Err(Error::Undeclared(format!("v[][{register}]")));
        };
        let at = self.chain(class, vector, port.variable, &[vertex]);
        Ok(self.load_pointer(at, Kind::Float, 4))
    }

    fn position_array(&mut self, class: u32) -> Id {
        let points = if class == storage::OUTPUT {
            self.tessellation.output_points
        } else {
            self.input_points().unwrap_or(1)
        };
        let (vector, len) = (self.float(4), self.number(points.max(1)));
        let array = self.build.kind(op::TYPE_ARRAY, &[vector, len]);
        self.built_in(built_in::POSITION, array, class)
    }

    fn written(&mut self, array: Id, register: u32) -> Value {
        let vector = self.float(4);
        let index = self.number(register);
        let pointer = self.chain(storage::PRIVATE, vector, array, &[index]);
        self.load_pointer(pointer, Kind::Float, 4)
    }

    pub(crate) fn flush_outputs(&mut self) -> Result<()> {
        if self.stage == Stage::Compute {
            return Ok(());
        }
        let array = self.ports.outputs_array;
        let point = if self.stage == Stage::Hull {
            let variable = self.built_in_input(built_in::INVOCATION_ID, Kind::Unsigned, 1);
            Some(self.load_pointer(variable, Kind::Unsigned, 1).id)
        } else {
            None
        };
        let ports: Vec<(u32, Port)> = self
            .ports
            .outputs
            .iter()
            .map(|(at, port)| (*at, *port))
            .collect();
        for (register, port) in ports {
            let value = self.written(array, register);
            let value = self.cast(value, port.kind);
            let mut to = port.variable;
            if let Some(point) = point {
                let vector = self.float(4);
                to = self.chain(storage::OUTPUT, vector, to, &[point]);
            }
            self.build.emit(op::STORE, &[to, value.id]);
        }
        let elements = self.interface.outputs.clone();
        for element in &elements {
            self.flush_system(array, element, point);
        }
        for (wanted, name) in [
            (system::CLIP_DISTANCE, built_in::CLIP_DISTANCE),
            (system::CULL_DISTANCE, built_in::CULL_DISTANCE),
        ] {
            let parts = distances(&elements, wanted);
            if parts.is_empty() || point.is_some() {
                continue;
            }
            let variable = self.distance_array(name, parts.len(), storage::OUTPUT);
            let scalar = self.float(1);
            for (index, (register, place)) in parts.into_iter().enumerate() {
                let value = self.written(array, register);
                let value = self.pick(value, &[place]);
                let index = self.number(index as u32);
                let at = self.chain(storage::OUTPUT, scalar, variable, &[index]);
                self.build.emit(op::STORE, &[at, value.id]);
            }
        }
        for (index, variable) in self.ports.streams.clone() {
            let output = self.adaptation.streams[index];
            let value = self.written(array, output.register);
            let value = self.pick(value, &places(output.mask));
            self.build.emit(op::STORE, &[variable, value.id]);
        }
        self.flush_pixel();
        Ok(())
    }

    fn flush_system(&mut self, array: Id, element: &Element, point: Option<Id>) {
        let is_shown = !self.is_pixel();
        match element.system_value {
            system::POSITION if is_shown => {
                let value = self.written(array, element.register);
                let vector = self.float(4);
                let to = if let Some(point) = point {
                    let variable = self.position_array(storage::OUTPUT);
                    self.chain(storage::OUTPUT, vector, variable, &[point])
                } else {
                    self.built_in(built_in::POSITION, vector, storage::OUTPUT)
                };
                self.build.emit(op::STORE, &[to, value.id]);
            }
            system::LAYER | system::VIEWPORT | system::PRIMITIVE | SHADING_RATE
                if is_shown && point.is_none() =>
            {
                let name = match element.system_value {
                    system::LAYER => built_in::LAYER,
                    system::VIEWPORT => built_in::VIEWPORT_INDEX,
                    SHADING_RATE => built_in::PRIMITIVE_SHADING_RATE,
                    _ => built_in::PRIMITIVE_ID,
                };
                let value = self.written(array, element.register);
                let place = places(element.mask).first().copied().unwrap_or_default();
                let value = self.pick(value, &[place]);
                let value = self.cast(value, Kind::Unsigned);
                let whole = self.unsigned(1);
                let to = self.built_in(name, whole, storage::OUTPUT);
                self.build.emit(op::STORE, &[to, value.id]);
            }
            _ => {}
        }
    }

    pub(crate) fn declare_pixel_output(&mut self, output: PixelOutput) {
        const DEPTH_REPLACING: u32 = 12;
        const DEPTH_GREATER: u32 = 14;
        const DEPTH_LESS: u32 = 15;
        const STENCIL_REPLACING: u32 = 5027;
        match output {
            PixelOutput::Depth(_) if self.ports.has_depth => {}
            PixelOutput::Depth(change) => {
                self.ports.has_depth = true;
                self.build.mode(&[DEPTH_REPLACING]);
                match change {
                    DepthChange::Any => {}
                    DepthChange::Further => self.build.mode(&[DEPTH_GREATER]),
                    DepthChange::Nearer => self.build.mode(&[DEPTH_LESS]),
                }
            }
            PixelOutput::Coverage => self.ports.has_coverage = true,
            PixelOutput::Stencil => {
                self.ports.has_stencil = true;
                self.build.capability(capability::STENCIL_OUTPUT);
                self.build.mode(&[STENCIL_REPLACING]);
            }
        }
    }

    fn flush_pixel(&mut self) {
        if self.ports.has_depth {
            let real = self.float(1);
            let to = self.built_in(built_in::FRAG_DEPTH, real, storage::OUTPUT);
            let depth = self.load_pointer(self.ports.depth, Kind::Float, 1);
            self.build.emit(op::STORE, &[to, depth.id]);
        }
        if self.ports.has_stencil {
            let whole = self.kind(Kind::Signed, 1);
            let to = self.built_in(built_in::FRAG_STENCIL, whole, storage::OUTPUT);
            let stencil = self.load_pointer(self.ports.stencil, Kind::Float, 1);
            let stencil = self.cast(stencil, Kind::Signed);
            self.build.emit(op::STORE, &[to, stencil.id]);
        }
        if self.ports.has_coverage {
            let variable = self.sample_mask(storage::OUTPUT);
            let (zero, scalar) = (self.number(0), self.kind(Kind::Signed, 1));
            let to = self.chain(storage::OUTPUT, scalar, variable, &[zero]);
            let coverage = self.load_pointer(self.ports.coverage, Kind::Float, 1);
            let coverage = self.cast(coverage, Kind::Signed);
            self.build.emit(op::STORE, &[to, coverage.id]);
        }
    }

    pub(crate) fn pass_control_points(&mut self) -> Result<()> {
        let variable = self.built_in_input(built_in::INVOCATION_ID, Kind::Unsigned, 1);
        let point = self.load_pointer(variable, Kind::Unsigned, 1).id;
        let vector = self.float(4);
        let inputs: Vec<(u32, Port)> = self
            .ports
            .inputs
            .iter()
            .map(|(at, port)| (*at, *port))
            .collect();
        for (register, port) in inputs {
            let at = self.chain(storage::INPUT, vector, port.variable, &[point]);
            let value = self.load_pointer(at, Kind::Float, 4);
            self.put(self.ports.outputs_array, register, 0xf, value);
        }
        for element in self.interface.inputs.clone() {
            if element.system_value == system::POSITION {
                let variable = self.position_array(storage::INPUT);
                let at = self.chain(storage::INPUT, vector, variable, &[point]);
                let value = self.load_pointer(at, Kind::Float, 4);
                self.put(self.ports.outputs_array, element.register, 0xf, value);
            }
        }
        self.flush_outputs()
    }

    pub(crate) fn flush_patch(&mut self) -> Result<()> {
        let array = self.ports.patch_array;
        let ports: Vec<(u32, Port)> = self
            .ports
            .patch
            .iter()
            .map(|(at, port)| (*at, *port))
            .collect();
        for (register, port) in ports {
            let value = self.written(array, register);
            self.build.emit(op::STORE, &[port.variable, value.id]);
        }
        let scalar = self.float(1);
        for (name, len) in [
            (built_in::TESS_LEVEL_OUTER, 4),
            (built_in::TESS_LEVEL_INNER, 2),
        ] {
            let len = self.number(len);
            let levels = self.build.kind(op::TYPE_ARRAY, &[scalar, len]);
            let variable = self.built_in(name, levels, storage::OUTPUT);
            self.build.decorate(variable, decoration::PATCH, &[]);
        }
        for element in self.interface.patch.clone() {
            let Some((name, index)) = factor(element.system_value) else {
                continue;
            };
            let value = self.written(array, element.register);
            let place = places(element.mask).first().copied().unwrap_or_default();
            let value = self.pick(value, &[place]);
            let variable = self.ports.built_ins[&(storage::OUTPUT, name)];
            let index = self.number(index);
            let to = self.chain(storage::OUTPUT, scalar, variable, &[index]);
            self.build.emit(op::STORE, &[to, value.id]);
        }
        Ok(())
    }

    pub(crate) fn input_variable(&self, register: u32) -> Option<Id> {
        self.ports.inputs.get(&register).map(|port| port.variable)
    }
}

fn factor(system_value: u32) -> Option<(u32, u32)> {
    if !(system::FIRST_FACTOR..=system::LAST_FACTOR).contains(&system_value) {
        return None;
    }
    let outer = |index| (built_in::TESS_LEVEL_OUTER, index);
    let inner = |index| (built_in::TESS_LEVEL_INNER, index);
    Some(match system_value - system::FIRST_FACTOR {
        index @ 0..4 => outer(index),
        index @ 4..6 => inner(index - 4),
        index @ 6..9 => outer(index - 6),
        9 => inner(0),
        10 => outer(1),
        _ => outer(0),
    })
}
