use std::collections::BTreeMap;

use super::decode::{File, Semantic, usage};
use super::flow::Block;
use super::textures::Sampled;
use super::{Fog, PixelState, Shape, VertexState, environment, location_of};
use crate::Slot;
use crate::emit::Emitter;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, decoration, math, op, storage};

const ORIGIN_UPPER_LEFT: u32 = 7;
const DEPTH_REPLACING: u32 = 12;
const POINT_COORDINATES: u32 = 16;
const POINT_SIZE: u32 = 1;

pub(super) const OWN: usize = 0;
pub(super) const STATE: usize = 1;

#[derive(Clone, Copy, Debug)]
pub(super) struct Variable {
    pub(super) pointer: Id,
    pub(super) kind: Kind,
    pub(super) count: usize,
}

pub(super) struct Machine<'a> {
    pub(super) emit: Emitter<'a>,
    pub(super) version: (u32, u32),
    pub(super) variables: BTreeMap<(File, u32), Variable>,
    pub(super) definitions: BTreeMap<(File, u32), [u32; 4]>,
    pub(super) textures: BTreeMap<u32, Sampled>,
    pub(super) shapes: Vec<Shape>,
    pub(super) declared: BTreeMap<u32, Shape>,
    pub(super) rows: Vec<Value>,
    pub(super) blocks: Vec<Block>,
    buffers: [Option<Id>; 2],
    pub(super) used_buffers: u32,
    pub(super) outputs: BTreeMap<u32, Variable>,
    pub(super) position: Option<Variable>,
    pub(super) point_size: Option<Variable>,
    pub(super) pixel: PixelState,
    pub(super) inputs: BTreeMap<u32, Value>,
    pub(super) pixel_place: Option<Value>,
}

impl<'a> Machine<'a> {
    pub(super) fn new(emit: Emitter<'a>) -> Self {
        Self {
            emit,
            version: (3, 0),
            variables: BTreeMap::new(),
            definitions: BTreeMap::new(),
            textures: BTreeMap::new(),
            shapes: Vec::new(),
            declared: BTreeMap::new(),
            rows: Vec::new(),
            blocks: Vec::new(),
            buffers: [None; 2],
            used_buffers: 0,
            outputs: BTreeMap::new(),
            position: None,
            point_size: None,
            pixel: PixelState::default(),
            inputs: BTreeMap::new(),
            pixel_place: None,
        }
    }

    pub(super) fn is_pixel(&self) -> bool {
        self.emit.is_pixel()
    }

    pub(super) fn variable(&mut self, kind: Kind, count: usize) -> Variable {
        let whole = self.emit.kind(kind, count);
        let zero = self.emit.build.constant(op::CONSTANT_NULL, whole, &[]);
        Variable {
            pointer: self.emit.build.local_with(whole, Some(zero)),
            kind,
            count,
        }
    }

    pub(super) fn get(&mut self, variable: Variable) -> Value {
        let Variable {
            pointer,
            kind,
            count,
        } = variable;
        self.emit.load_pointer(pointer, kind, count)
    }

    pub(super) fn set(&mut self, variable: Variable, value: Value) {
        self.emit
            .build
            .emit(op::STORE, &[variable.pointer, value.id]);
    }

    pub(super) fn row(&mut self, buffer: usize, row: u32, beyond: Option<Value>) -> Value {
        let variable = self.buffer(buffer);
        let vector = self.emit.float(4);
        let mut index = self.emit.signed_number(row as i32);
        if let Some(beyond) = beyond {
            let sum = self
                .emit
                .compute(op::I_ADD, Kind::Signed, 1, &[beyond.id, index]);
            let (zero, last) = (self.emit.signed_number(0), self.emit.signed_number(4095));
            let above = self
                .emit
                .mathematics(math::S_MAX, Kind::Signed, 1, &[sum.id, zero]);
            index = self
                .emit
                .mathematics(math::S_MIN, Kind::Signed, 1, &[above.id, last])
                .id;
        }
        let zero = self.emit.number(0);
        let at = self
            .emit
            .chain(storage::UNIFORM, vector, variable, &[zero, index]);
        self.emit.load_pointer(at, Kind::Float, 4)
    }

    fn buffer(&mut self, number: usize) -> Id {
        if let Some(known) = self.buffers[number] {
            return known;
        }
        let block = self.emit.constants_block();
        let variable = self.emit.build.global(block, storage::UNIFORM);
        let set = self.emit.stage.set();
        let binding = Slot::Constants(number as u32).binding();
        self.emit.decorate_binding(variable, set, binding);
        self.buffers[number] = Some(variable);
        self.used_buffers |= 1 << number;
        variable
    }

    pub(super) fn state(&mut self, row: u32) -> Value {
        self.row(STATE, row, None)
    }

    pub(super) fn number(&mut self, value: f32, count: usize) -> Value {
        self.emit.constant(Kind::Float, count, value.to_bits())
    }

    pub(super) fn numbers(&mut self, values: &[f32]) -> Value {
        let bits: Vec<u32> = values.iter().map(|value| value.to_bits()).collect();
        self.emit.constants(Kind::Float, &bits)
    }

    pub(super) fn part(&mut self, value: Value, place: usize) -> Value {
        self.emit.pick(value, &[place])
    }

    pub(super) fn parts(&mut self, value: Value, places: &[usize]) -> Value {
        self.emit.pick(value, places)
    }

    pub(super) fn join(&mut self, parts: &[Value]) -> Value {
        self.emit.join(parts)
    }

    fn both(&mut self, operation: u16, a: Value, b: Value) -> Value {
        let count = a.count.max(b.count);
        let (a, b) = (self.emit.spread(a, count), self.emit.spread(b, count));
        self.emit
            .compute(operation, Kind::Float, count, &[a.id, b.id])
    }

    fn both_by(&mut self, function: u32, a: Value, b: Value) -> Value {
        let count = a.count.max(b.count);
        let (a, b) = (self.emit.spread(a, count), self.emit.spread(b, count));
        self.emit
            .mathematics(function, Kind::Float, count, &[a.id, b.id])
    }

    pub(super) fn add(&mut self, a: Value, b: Value) -> Value {
        self.both(op::F_ADD, a, b)
    }

    pub(super) fn sub(&mut self, a: Value, b: Value) -> Value {
        self.both(op::F_SUB, a, b)
    }

    pub(super) fn mul(&mut self, a: Value, b: Value) -> Value {
        self.both(op::F_MUL, a, b)
    }

    pub(super) fn div(&mut self, a: Value, b: Value) -> Value {
        self.both(op::F_DIV, a, b)
    }

    pub(super) fn min(&mut self, a: Value, b: Value) -> Value {
        self.both_by(math::N_MIN, a, b)
    }

    pub(super) fn max(&mut self, a: Value, b: Value) -> Value {
        self.both_by(math::N_MAX, a, b)
    }

    pub(super) fn by(&mut self, function: u32, value: Value) -> Value {
        self.emit
            .mathematics(function, Kind::Float, value.count, &[value.id])
    }

    pub(super) fn negate(&mut self, value: Value) -> Value {
        self.emit
            .compute(op::F_NEGATE, value.kind, value.count, &[value.id])
    }

    pub(super) fn dot(&mut self, a: Value, b: Value) -> Value {
        if a.count == 1 {
            return self.mul(a, b);
        }
        self.emit.compute(op::DOT, Kind::Float, 1, &[a.id, b.id])
    }

    pub(super) fn saturate(&mut self, value: Value) -> Value {
        let (zero, one) = (self.number(0.0, value.count), self.number(1.0, value.count));
        self.emit.mathematics(
            math::N_CLAMP,
            Kind::Float,
            value.count,
            &[value.id, zero.id, one.id],
        )
    }

    pub(super) fn mix(&mut self, share: Value, a: Value, b: Value) -> Value {
        let difference = self.sub(a, b);
        let part = self.mul(share, difference);
        self.add(part, b)
    }

    pub(super) fn compare(&mut self, operation: u16, a: Value, b: Value) -> Value {
        let count = a.count.max(b.count);
        let (a, b) = (self.emit.spread(a, count), self.emit.spread(b, count));
        self.emit
            .compute(operation, Kind::Bool, count, &[a.id, b.id])
    }

    pub(super) fn choose(&mut self, condition: Value, yes: Value, no: Value) -> Value {
        let count = yes.count.max(no.count).max(condition.count);
        let condition = self.emit.spread(condition, count);
        let (yes, no) = (self.emit.spread(yes, count), self.emit.spread(no, count));
        self.emit
            .compute(op::SELECT, yes.kind, count, &[condition.id, yes.id, no.id])
    }

    pub(super) fn inverse_root(&mut self, value: Value) -> Value {
        let length = self.by(math::F_ABS, value);
        let root = self.by(math::INVERSE_SQRT, length);
        let most = self.number(f32::MAX, value.count);
        self.min(root, most)
    }

    pub(super) fn power_of_two(&mut self, value: Value) -> Value {
        let power = self.by(math::EXP2, value);
        let most = self.number(f32::MAX, value.count);
        self.min(power, most)
    }

    pub(super) fn logarithm(&mut self, value: Value) -> Value {
        let absolute = self.by(math::F_ABS, value);
        let logarithm = self.by(math::LOG2, absolute);
        let least = self.number(f32::MIN, value.count);
        self.max(logarithm, least)
    }

    pub(super) fn power(&mut self, base: Value, exponent: Value) -> Value {
        let logarithm = self.logarithm(base);
        let product = self.mul(logarithm, exponent);
        self.power_of_two(product)
    }

    pub(super) fn output(&mut self, location: u32) -> Variable {
        if let Some(known) = self.outputs.get(&location) {
            return *known;
        }
        let variable = self.variable(Kind::Float, 4);
        self.outputs.insert(location, variable);
        variable
    }

    pub(super) fn position_output(&mut self) -> Variable {
        if let Some(known) = self.position {
            return known;
        }
        let variable = self.variable(Kind::Float, 4);
        self.position = Some(variable);
        variable
    }

    pub(super) fn point_size_output(&mut self) -> Variable {
        if let Some(known) = self.point_size {
            return known;
        }
        let variable = self.variable(Kind::Float, 1);
        self.point_size = Some(variable);
        variable
    }

    fn built_in(&mut self, name: u32, kind: Id, class: u32) -> Id {
        let variable = self.emit.build.global(kind, class);
        self.emit
            .build
            .decorate(variable, decoration::BUILT_IN, &[name]);
        variable
    }

    pub(super) fn attribute(&mut self, register: u32) -> Value {
        let kind = self.emit.float(4);
        let variable = self.emit.build.global(kind, storage::INPUT);
        self.emit
            .build
            .decorate(variable, decoration::LOCATION, &[register]);
        self.emit.load_pointer(variable, Kind::Float, 4)
    }

    pub(super) fn finish_vertex(&mut self, state: &VertexState) {
        let position = self.position_output();
        let mut place = self.get(position);
        if state.clip_planes > 0 {
            let len = self.emit.number(state.clip_planes.into());
            let one = self.emit.float(1);
            let array = self.emit.build.kind(op::TYPE_ARRAY, &[one, len]);
            self.emit.build.capability(capability::CLIP_DISTANCE);
            let distances = self.built_in(built_in::CLIP_DISTANCE, array, storage::OUTPUT);
            for index in 0..state.clip_planes {
                let plane = self.state(environment::CLIP_PLANES + u32::from(index));
                let distance = self.dot(place, plane);
                let index = self.emit.number(index.into());
                let at = self.emit.chain(storage::OUTPUT, one, distances, &[index]);
                self.emit.build.emit(op::STORE, &[at, distance.id]);
            }
        }
        let shift = self.state(environment::SHIFT);
        let shift = self.parts(shift, &[0, 1]);
        let (across, depth) = (self.parts(place, &[0, 1]), self.parts(place, &[2, 3]));
        let w = self.part(place, 3);
        let shift = self.mul(shift, w);
        let across = self.add(across, shift);
        place = self.join(&[across, depth]);
        let four = self.emit.float(4);
        let target = self.built_in(built_in::POSITION, four, storage::OUTPUT);
        self.emit.build.emit(op::STORE, &[target, place.id]);
        let limits = self.state(environment::POINT);
        let size = match self.point_size {
            Some(size) => self.get(size),
            None => self.part(limits, 0),
        };
        let (least, most) = (self.part(limits, 1), self.part(limits, 2));
        let size = self.max(size, least);
        let size = self.min(size, most);
        let one = self.emit.float(1);
        let target = self.built_in(POINT_SIZE, one, storage::OUTPUT);
        self.emit.build.emit(op::STORE, &[target, size.id]);
        let outputs = std::mem::take(&mut self.outputs);
        for (location, variable) in outputs {
            const COLORS: u32 = 2;
            let mut value = self.get(variable);
            if location < COLORS && self.version.0 < 3 {
                value = self.saturate(value);
            }
            let target = self.emit.build.global(four, storage::OUTPUT);
            self.emit
                .build
                .decorate(target, decoration::LOCATION, &[location]);
            self.emit.build.emit(op::STORE, &[target, value.id]);
        }
        self.emit.build.emit(op::RETURN, &[]);
    }

    pub(super) fn expect_pixel(&mut self, state: &PixelState) {
        self.pixel = *state;
        self.emit.build.mode(&[ORIGIN_UPPER_LEFT]);
    }

    pub(super) fn input(&mut self, semantic: Semantic, is_centroid: bool) -> Value {
        let location = location_of(semantic);
        if let Some(known) = self.inputs.get(&location) {
            return *known;
        }
        let is_color = semantic.usage == usage::COLOR;
        let is_coordinates = semantic.usage == usage::COORDINATES;
        let value = if self.pixel.is_point && is_coordinates {
            let two = self.emit.float(2);
            let place = self.built_in(POINT_COORDINATES, two, storage::INPUT);
            let place = self.emit.load_pointer(place, Kind::Float, 2);
            let rest = self.numbers(&[0.0, 1.0]);
            self.join(&[place, rest])
        } else if self.pixel.provided >> location & 1 == 0 {
            match (semantic.usage, semantic.index) {
                (usage::COLOR, 0) => self.number(1.0, 4),
                (usage::COORDINATES, _) if self.version.0 < 3 => {
                    self.numbers(&[0.0, 0.0, 0.0, 1.0])
                }
                _ => self.number(0.0, 4),
            }
        } else {
            let kind = self.emit.float(4);
            let variable = self.emit.build.global(kind, storage::INPUT);
            let build = &mut self.emit.build;
            build.decorate(variable, decoration::LOCATION, &[location]);
            if is_color && self.pixel.is_flat {
                build.decorate(variable, decoration::FLAT, &[]);
            } else if is_centroid {
                build.decorate(variable, decoration::CENTROID, &[]);
            }
            self.emit.load_pointer(variable, Kind::Float, 4)
        };
        self.inputs.insert(location, value);
        value
    }

    pub(super) fn pixel_place(&mut self) -> Value {
        if let Some(known) = self.pixel_place {
            return known;
        }
        let kind = self.emit.float(4);
        let variable = self.built_in(built_in::FRAG_COORD, kind, storage::INPUT);
        let place = self.emit.load_pointer(variable, Kind::Float, 4);
        self.pixel_place = Some(place);
        place
    }

    pub(super) fn side(&mut self) -> Value {
        let kind = self.emit.kind(Kind::Bool, 1);
        let variable = self.built_in(built_in::FRONT_FACING, kind, storage::INPUT);
        let is_front = self.emit.load_pointer(variable, Kind::Bool, 1);
        let (one, other) = (self.number(1.0, 1), self.number(-1.0, 1));
        self.choose(is_front, one, other)
    }

    pub(super) fn drop_if(&mut self, condition: Value) {
        self.emit.build.capability(capability::DEMOTE);
        let (gone, goes_on) = (self.emit.build.id(), self.emit.build.id());
        let build = &mut self.emit.build;
        build.emit(op::SELECTION_MERGE, &[goes_on, 0]);
        build.emit(op::BRANCH_CONDITIONAL, &[condition.id, gone, goes_on]);
        build.label(gone);
        build.emit(op::DEMOTE, &[]);
        build.emit(op::BRANCH, &[goes_on]);
        build.label(goes_on);
    }

    fn test_alpha(&mut self, function: u8, color: Value) {
        let operation = match function {
            1 => None,
            2 => Some(op::F_ORD_LESS_THAN),
            3 => Some(op::F_ORD_EQUAL),
            4 => Some(op::F_ORD_LESS_EQUAL),
            5 => Some(op::F_ORD_GREATER_THAN),
            6 => Some(op::F_UNORD_NOT_EQUAL),
            7 => Some(op::F_ORD_GREATER_EQUAL),
            _ => return,
        };
        let alpha = self.part(color, 3);
        let alpha = self.saturate(alpha);
        let most = self.number(255.0, 1);
        let alpha = self.mul(alpha, most);
        let alpha = self.by(math::ROUND_EVEN, alpha);
        let limits = self.state(environment::LIMITS);
        let reference = self.part(limits, 0);
        let fails = match operation {
            Some(operation) => {
                let passes = self.compare(operation, alpha, reference);
                self.emit
                    .compute(op::LOGICAL_NOT, Kind::Bool, 1, &[passes.id])
            }
            None => self.compare(op::F_ORD_EQUAL, alpha, alpha),
        };
        self.drop_if(fails);
    }

    pub(super) fn fog_share(&mut self, fog: Fog, depth: Value) -> Value {
        const TO_POWER_OF_TWO: f32 = std::f32::consts::LOG2_E;
        let limits = self.state(environment::LIMITS);
        let share = match fog {
            Fog::Exponential | Fog::Squared => {
                let density = self.part(limits, 3);
                let mut product = self.mul(depth, density);
                if fog == Fog::Squared {
                    product = self.mul(product, product);
                }
                let scale = self.number(-TO_POWER_OF_TWO, 1);
                let exponent = self.mul(product, scale);
                self.by(math::EXP2, exponent)
            }
            _ => {
                let (scale, end) = (self.part(limits, 1), self.part(limits, 2));
                let left = self.sub(end, depth);
                self.mul(left, scale)
            }
        };
        self.saturate(share)
    }

    fn apply_fog(&mut self, state: &PixelState, color: Value) -> Value {
        let share = match state.fog {
            Fog::None => return color,
            Fog::Vertex => {
                let fog = Semantic {
                    usage: usage::FOG,
                    index: 0,
                };
                let fog = self.input(fog, false);
                let share = self.part(fog, 0);
                self.saturate(share)
            }
            fog => {
                let place = self.pixel_place();
                let depth = if state.has_eye_fog {
                    let one = self.number(1.0, 1);
                    let inverse = self.part(place, 3);
                    self.div(one, inverse)
                } else {
                    self.part(place, 2)
                };
                self.fog_share(fog, depth)
            }
        };
        let (own, alpha) = (self.parts(color, &[0, 1, 2]), self.part(color, 3));
        let fog = self.state(environment::FOG_COLOR);
        let fog = self.parts(fog, &[0, 1, 2]);
        let mixed = self.mix(share, own, fog);
        self.join(&[mixed, alpha])
    }

    pub(super) fn finish_pixel(&mut self, state: &PixelState, version: (u32, u32)) {
        const TARGETS: u32 = 4;
        if version.0 < 2 {
            let color = self.register(File::Temporary, 0);
            self.variables.insert((File::TargetOutput, 0), color);
        }
        for index in 0..TARGETS {
            let Some(variable) = self.variables.get(&(File::TargetOutput, index)).copied() else {
                continue;
            };
            let mut color = self.get(variable);
            if index == 0 {
                self.test_alpha(state.alpha_test, color);
                if version.0 < 3 {
                    color = self.apply_fog(state, color);
                }
            }
            let kind = self.emit.float(4);
            let target = self.emit.build.global(kind, storage::OUTPUT);
            self.emit
                .build
                .decorate(target, decoration::LOCATION, &[index]);
            self.emit.build.emit(op::STORE, &[target, color.id]);
        }
        if let Some(depth) = self.variables.get(&(File::DepthOutput, 0)).copied() {
            let depth = self.get(depth);
            let depth = self.part(depth, 0);
            let kind = self.emit.float(1);
            let target = self.built_in(built_in::FRAG_DEPTH, kind, storage::OUTPUT);
            self.emit.build.mode(&[DEPTH_REPLACING]);
            self.emit.build.emit(op::STORE, &[target, depth.id]);
        }
        self.emit.build.emit(op::RETURN, &[]);
    }
}
