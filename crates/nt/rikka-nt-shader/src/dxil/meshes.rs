use std::collections::BTreeMap;

use super::code::operation;
use super::entry::{Entry, Signature, semantic};
use super::memory::Place;
use super::module::{Operation, Type, ValueId};
use super::{Lowering, module::TypeId};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, decoration, op, storage};
use crate::{Error, PrimitiveInput, PrimitiveSource, Result, Stage};

#[derive(Clone, Copy, Debug)]
pub(super) struct MeshState {
    pub(super) most_vertices: u32,
    pub(super) most_primitives: u32,
    pub(super) topology: u32,
}

const LINES: u32 = 1;
const REGISTER_LEN: usize = 4;

#[derive(Debug, Default)]
pub(super) struct Outputs {
    vertices: BTreeMap<u32, Id>,
    primitives: BTreeMap<u32, Id>,
    position: Id,
    corners: Id,
}

fn vertex_registers(entry: &Entry) -> u32 {
    let ends = entry.outputs.iter().filter_map(|element| {
        let (first, _) = element.place?;
        Some(first + element.rows)
    });
    ends.max().unwrap_or_default()
}

fn primitive_built_in(element: &Signature) -> Option<(u32, Kind)> {
    Some(match element.semantic {
        semantic::PRIMITIVE => (built_in::PRIMITIVE_ID, Kind::Unsigned),
        semantic::LAYER => (built_in::LAYER, Kind::Unsigned),
        semantic::VIEWPORT => (built_in::VIEWPORT_INDEX, Kind::Unsigned),
        semantic::SHADING_RATE => (built_in::PRIMITIVE_SHADING_RATE, Kind::Unsigned),
        semantic::CULL_PRIMITIVE => (built_in::CULL_PRIMITIVE, Kind::Bool),
        _ => return None,
    })
}

pub(super) fn primitive_inputs(mesh: &Entry, pixel: &Entry) -> Vec<PrimitiveInput> {
    let first_location = vertex_registers(mesh);
    let mut inputs = Vec::new();
    for input in &pixel.inputs {
        let is_same = |output: &&Signature| {
            output.name.eq_ignore_ascii_case(&input.name) && output.index == input.index
        };
        let Some(output) = mesh.patch.iter().find(is_same) else {
            continue;
        };
        let Some((register, column)) = input.place else {
            continue;
        };
        for row in 0..input.rows {
            let source = match (primitive_built_in(output), output.place) {
                (None, Some((first, column))) => PrimitiveSource::Location {
                    location: first_location + first + row,
                    component: column,
                },
                _ => PrimitiveSource::System,
            };
            inputs.push(PrimitiveInput {
                register: register + row,
                mask: (((1u32 << input.columns) - 1) << column) as u8,
                source,
            });
        }
    }
    inputs
}

impl Lowering<'_> {
    pub(super) fn declare_mesh(&mut self, state: MeshState) {
        const OUTPUT_VERTICES: u32 = 26;
        const OUTPUT_PRIMITIVES: u32 = 5270;
        const OUTPUT_LINES: u32 = 5269;
        const OUTPUT_TRIANGLES: u32 = 5298;
        self.needs(&[capability::MESHES]);
        let is_lines = state.topology == LINES;
        self.build
            .mode(&[OUTPUT_VERTICES, state.most_vertices.max(1)]);
        self.build
            .mode(&[OUTPUT_PRIMITIVES, state.most_primitives.max(1)]);
        self.build.mode(&[if is_lines {
            OUTPUT_LINES
        } else {
            OUTPUT_TRIANGLES
        }]);
        let entry = self.entry;
        let mut outputs = Outputs::default();
        let register = self.float(REGISTER_LEN);
        let vertex_count = self.number(state.most_vertices.max(1));
        let primitive_count = self.number(state.most_primitives.max(1));
        let vertices = self.build.kind(op::TYPE_ARRAY, &[register, vertex_count]);
        for element in &entry.outputs {
            let Some((first, _)) = element.place else {
                continue;
            };
            match element.semantic {
                semantic::POSITION => {
                    outputs.position = self.built_in(built_in::POSITION, vertices, storage::OUTPUT);
                }
                semantic::CLIP_DISTANCE | semantic::CULL_DISTANCE => {}
                _ => {
                    for row in first..first + element.rows {
                        outputs.vertices.entry(row).or_insert_with(|| {
                            let variable = self.build.global(vertices, storage::OUTPUT);
                            self.build.decorate(variable, decoration::LOCATION, &[row]);
                            variable
                        });
                    }
                }
            }
        }
        for name in [built_in::CLIP_DISTANCE, built_in::CULL_DISTANCE] {
            self.declare_distances(name, vertex_count);
        }
        let first_location = vertex_registers(entry);
        let primitives = self
            .build
            .kind(op::TYPE_ARRAY, &[register, primitive_count]);
        for element in &entry.patch {
            if let Some((name, kind)) = primitive_built_in(element) {
                let of = self.kind(kind, 1);
                let array = self.build.kind(op::TYPE_ARRAY, &[of, primitive_count]);
                let variable = self.built_in(name, array, storage::OUTPUT);
                self.build
                    .decorate(variable, decoration::PER_PRIMITIVE, &[]);
                continue;
            }
            let Some((first, _)) = element.place else {
                continue;
            };
            for row in first..first + element.rows {
                outputs.primitives.entry(row).or_insert_with(|| {
                    let variable = self.build.global(primitives, storage::OUTPUT);
                    self.build
                        .decorate(variable, decoration::LOCATION, &[first_location + row]);
                    self.build
                        .decorate(variable, decoration::PER_PRIMITIVE, &[]);
                    variable
                });
            }
        }
        let (name, corners) = if is_lines {
            (built_in::LINE_INDICES, 2)
        } else {
            (built_in::TRIANGLE_INDICES, 3)
        };
        let corners = self.unsigned(corners);
        let array = self.build.kind(op::TYPE_ARRAY, &[corners, primitive_count]);
        outputs.corners = self.built_in(name, array, storage::OUTPUT);
        self.stage_state.mesh = outputs;
    }

    fn distances_before(&self, element: &Signature) -> u32 {
        let place = |element: &Signature| element.place.unwrap_or_default();
        let before =
            self.entry.outputs.iter().filter(|other| {
                other.semantic == element.semantic && place(other) < place(element)
            });
        before.map(|other| other.rows * other.columns).sum()
    }

    fn declare_distances(&mut self, name: u32, vertex_count: Id) {
        let wanted = if name == built_in::CLIP_DISTANCE {
            semantic::CLIP_DISTANCE
        } else {
            semantic::CULL_DISTANCE
        };
        let elements = self.entry.outputs.iter();
        let count: u32 = elements
            .filter(|element| element.semantic == wanted)
            .map(|element| element.rows * element.columns)
            .sum();
        if count > 0 {
            let (real, count) = (self.float(1), self.number(count));
            let of_vertex = self.build.kind(op::TYPE_ARRAY, &[real, count]);
            let array = self.build.kind(op::TYPE_ARRAY, &[of_vertex, vertex_count]);
            self.built_in(name, array, storage::OUTPUT);
        }
    }

    pub(super) fn mesh_operation(&mut self, number: u32, arguments: &[ValueId]) -> Result<bool> {
        match number {
            168 => {
                let counts = [self.value(arguments[1])?, self.value(arguments[2])?];
                self.build.emit(op::SET_MESH_OUTPUTS, &counts);
            }
            169 => self.store_corners(arguments)?,
            170 => {}
            171 => self.store_vertex(arguments)?,
            172 => self.store_primitive(arguments)?,
            173 => self.dispatch_meshes(arguments)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn store_corners(&mut self, arguments: &[ValueId]) -> Result<()> {
        let is_lines = self.entry.mesh.is_some_and(|state| state.topology == LINES);
        let count = if is_lines { 2 } else { 3 };
        let primitive = self.value(arguments[1])?;
        let corners = self.vector(&arguments[2..2 + count])?;
        let (kind, variable) = (self.unsigned(count), self.stage_state.mesh.corners);
        let at = self.chain(storage::OUTPUT, kind, variable, &[primitive]);
        self.build.emit(op::STORE, &[at, corners.id]);
        Ok(())
    }

    fn beyond(&mut self, element: &Signature, row: ValueId, column: ValueId) -> Result<Id> {
        let column = self.fixed(column)?;
        if let Some(row) = self.constant_number(row) {
            return Ok(self.number(row as u32 * element.columns + column));
        }
        let (row, columns, column) = (
            self.value(row)?,
            self.number(element.columns),
            self.number(column),
        );
        let start = self.compute(op::I_MUL, Kind::Unsigned, 1, &[row, columns]);
        Ok(self
            .compute(op::I_ADD, Kind::Unsigned, 1, &[start.id, column])
            .id)
    }

    fn store_vertex(&mut self, arguments: &[ValueId]) -> Result<()> {
        let entry = self.entry;
        let element = self.element(&entry.outputs, arguments[1])?;
        let value = self.typed(arguments[4])?;
        let value = self.for_register(value, element);
        let vertex = self.value(arguments[5])?;
        let name = match element.semantic {
            semantic::CLIP_DISTANCE => built_in::CLIP_DISTANCE,
            semantic::CULL_DISTANCE => built_in::CULL_DISTANCE,
            _ => {
                let known = if element.semantic == semantic::POSITION {
                    Some(self.stage_state.mesh.position)
                } else {
                    None
                };
                return self.store_register(element, known, arguments, (vertex, value), false);
            }
        };
        let before = self.distances_before(element);
        let beyond = self.beyond(element, arguments[2], arguments[3])?;
        let before = self.number(before);
        let index = self.compute(op::I_ADD, Kind::Unsigned, 1, &[before, beyond]);
        let real = self.float(1);
        let variable = self.built_in(name, real, storage::OUTPUT);
        let at = self.chain(storage::OUTPUT, real, variable, &[vertex, index.id]);
        self.build.emit(op::STORE, &[at, value.id]);
        Ok(())
    }

    fn store_register(
        &mut self,
        element: &Signature,
        known: Option<Id>,
        arguments: &[ValueId],
        (index, value): (Id, Value),
        is_primitive: bool,
    ) -> Result<()> {
        let Some((first, column)) = element.place else {
            return Ok(());
        };
        let row = self.fixed(arguments[2])?;
        let outputs = &self.stage_state.mesh;
        let registers = if is_primitive {
            &outputs.primitives
        } else {
            &outputs.vertices
        };
        let variable = known
            .or_else(|| registers.get(&(first + row)).copied())
            .ok_or_else(|| Error::Undeclared(format!("o{}", first + row)))?;
        let column = column + self.fixed(arguments[3])?;
        let (column, real) = (self.number(column), self.float(1));
        let at = self.chain(storage::OUTPUT, real, variable, &[index, column]);
        self.build.emit(op::STORE, &[at, value.id]);
        Ok(())
    }

    fn store_primitive(&mut self, arguments: &[ValueId]) -> Result<()> {
        let entry = self.entry;
        let element = self.element(&entry.patch, arguments[1])?;
        let value = self.typed(arguments[4])?;
        let primitive = self.value(arguments[5])?;
        let Some((name, kind)) = primitive_built_in(element) else {
            let value = self.for_register(value, element);
            return self.store_register(element, None, arguments, (primitive, value), true);
        };
        let value = match (kind, value.kind) {
            (Kind::Bool, Kind::Bool) => value,
            (Kind::Bool, _) => self.is_nonzero(value),
            _ => self.cast(value, kind),
        };
        let kind = self.kind(kind, 1);
        let variable = self.built_in(name, kind, storage::OUTPUT);
        let at = self.chain(storage::OUTPUT, kind, variable, &[primitive]);
        self.build.emit(op::STORE, &[at, value.id]);
        Ok(())
    }

    fn task_payload(&mut self, holds: TypeId) -> Id {
        let kind = self.memory_kind(holds, true);
        if let Some(known) = self.stage_state.handed.get(&(storage::TASK_PAYLOAD, kind)) {
            return *known;
        }
        self.needs(&[capability::MESHES]);
        let variable = self.build.global(kind, storage::TASK_PAYLOAD);
        self.stage_state
            .handed
            .insert((storage::TASK_PAYLOAD, kind), variable);
        variable
    }

    pub(super) fn payload_place(&mut self, address: ValueId) -> Result<Option<Place>> {
        const PAYLOAD: u32 = 170;
        let function = self.function;
        let Some(Operation::Call { arguments, .. }) = operation(function, address) else {
            return Ok(None);
        };
        if self.fixed(arguments[0])? != PAYLOAD {
            return Ok(None);
        }
        let Type::Pointer { to, .. } = *self.module.kind(function.values[address as usize].kind)
        else {
            return Err(Error::Damaged("payload"));
        };
        let variable = self.task_payload(to);
        Ok(Some(Place::whole(storage::TASK_PAYLOAD, variable, to)))
    }

    fn dispatch_meshes(&mut self, arguments: &[ValueId]) -> Result<()> {
        let counts = [1, 2, 3].map(|index| self.value(arguments[index]));
        let [x, y, z] = counts;
        let from = self.way(arguments[4])?;
        let variable = self.task_payload(from.kind);
        let to = Place::whole(storage::TASK_PAYLOAD, variable, from.kind);
        self.copy_place(&from, &to);
        self.build
            .emit(op::EMIT_MESH_TASKS, &[x?, y?, z?, variable]);
        self.end();
        Ok(())
    }

    pub(super) fn is_in_groups(&self) -> bool {
        matches!(
            self.stage,
            Stage::Compute | Stage::Mesh | Stage::Amplification
        )
    }
}
