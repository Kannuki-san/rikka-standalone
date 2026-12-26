use std::collections::{BTreeMap, BTreeSet};

use super::Lowering;
use super::entry::{Signature, semantic};
use super::meshes;
use super::module::{Definition, ValueId};
use crate::emit::interface::{DepthChange, PixelOutput};
use crate::emit::roots::Place;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, math, op, storage};
use crate::{Error, Result, Stage};

const SCOPE_WORKGROUP: u32 = 2;
const SCOPE_INVOCATION: u32 = 4;
const NO_CONTROL: u32 = 0;

#[derive(Debug, Default)]
pub(super) struct State {
    pub(super) places: BTreeMap<(u32, u32, u32, Id), Place>,
    pub(super) has_derivatives: bool,
    pub(super) has_ordered_views: bool,
    pub(super) per_vertex: BTreeSet<(u32, u32)>,
    pub(super) handed: BTreeMap<(u32, Id), Id>,
    pub(super) mesh: meshes::Outputs,
}

#[derive(Clone, Copy, Debug)]
enum Spot {
    Register { row: Id, column: u32 },
    Depth,
    Coverage,
    Stencil,
    Nowhere,
}

impl Lowering<'_> {
    pub(super) fn declare_stage(&mut self) -> Result<()> {
        let entry = self.entry;
        if entry.stage.is_for_rays() {
            self.needs(&[capability::RAY_TRACING]);
            return Ok(());
        }
        if matches!(entry.stage, Stage::Mesh | Stage::Amplification) {
            self.needs(&[capability::MESHES]);
            self.set_group(entry.thread_counts);
            if let Some(state) = entry.mesh {
                self.declare_mesh(state);
            }
            return Ok(());
        }
        if entry.stage == Stage::Pixel {
            if entry.flags.forces_early_tests() {
                self.test_early();
            }
            if self.stage_state.has_ordered_views {
                self.keep_order();
            }
            for element in &entry.inputs {
                if let Some((first, _)) = element.place {
                    for row in 0..element.rows {
                        if self.stage_state.per_vertex.contains(&(element.id, row)) {
                            self.ports.per_vertex.insert(first + row);
                        }
                    }
                    for row in first..first + element.rows {
                        self.ports.interpolations.insert(row, element.interpolation);
                    }
                }
            }
            for element in &entry.outputs {
                let output = match element.semantic {
                    semantic::DEPTH => PixelOutput::Depth(DepthChange::Any),
                    semantic::DEPTH_LESS_EQUAL => PixelOutput::Depth(DepthChange::Nearer),
                    semantic::DEPTH_GREATER_EQUAL => PixelOutput::Depth(DepthChange::Further),
                    semantic::COVERAGE => PixelOutput::Coverage,
                    semantic::STENCIL => PixelOutput::Stencil,
                    _ => continue,
                };
                self.declare_pixel_output(output);
            }
        }
        if entry.stage == Stage::Compute {
            self.set_group(entry.thread_counts);
            if self.stage_state.has_derivatives {
                self.derive_in_group(entry.thread_counts);
            }
        }
        if let Some(state) = entry.geometry {
            self.take_primitives(state.primitive)?;
            self.make_primitives(state.topology);
            self.limit_vertices(state.most_vertices);
            self.run_often(state.instances.max(1));
        }
        if let Some(state) = entry.hull {
            self.tessellation.input_points = state.input_points;
            self.tessellation.output_points = state.output_points;
            self.limit_vertices(state.output_points.max(1));
            self.set_domain(state.domain);
            self.set_partitioning(state.partitioning);
            self.set_tessellated(state.primitive);
        }
        if let Some((domain, points)) = entry.domain {
            self.set_domain(domain);
            self.tessellation.input_points = points;
        }
        self.declare_ports()
    }

    pub(super) fn main(&mut self) -> Result<()> {
        let entry = self.entry;
        if self.stage_state.has_ordered_views {
            self.build.emit(op::BEGIN_INTERLOCK, &[]);
        }
        let Some(hull) = entry.hull else {
            let function = entry.function.ok_or(Error::Damaged("entry"))?;
            let arguments = self.ray_arguments(function)?;
            self.inline(function, arguments, true)?;
            return Ok(());
        };
        let points = entry
            .function
            .filter(|function| !self.module.functions[*function as usize].blocks.is_empty());
        if let Some(points) = points {
            self.inline(points, Vec::new(), false)?;
            self.flush_outputs()?;
        } else {
            self.pass_control_points()?;
        }
        let [group, invocation, none] =
            [SCOPE_WORKGROUP, SCOPE_INVOCATION, 0].map(|number| self.number(number));
        self.build
            .emit(op::CONTROL_BARRIER, &[group, invocation, none]);
        let point = self.own_input(built_in::INVOCATION_ID);
        let is_first = self.compute(op::I_EQUAL, Kind::Bool, 1, &[point.id, none]);
        let (yes, merge) = (self.build.id(), self.build.id());
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build
            .emit(op::BRANCH_CONDITIONAL, &[is_first.id, yes, merge]);
        self.label(yes);
        if let Some(Definition::Function(index)) = self
            .module
            .values
            .get(hull.patch_function as usize)
            .map(|value| &value.definition)
        {
            self.inline(*index, Vec::new(), false)?;
        }
        self.flush_patch()?;
        self.branch(merge);
        self.label(merge);
        Ok(())
    }

    pub(super) fn finish_entry(&mut self) -> Result<()> {
        if self.stage_state.has_ordered_views {
            self.build.emit(op::END_INTERLOCK, &[]);
        }
        match self.entry.stage {
            Stage::Geometry | Stage::Compute | Stage::Mesh | Stage::Amplification => Ok(()),
            stage if stage.is_for_rays() => Ok(()),
            _ => self.flush_outputs(),
        }
    }

    pub(super) fn own_input(&mut self, name: u32) -> Value {
        let variable = self.built_in_input(name, Kind::Unsigned, 1);
        self.load_pointer(variable, Kind::Unsigned, 1)
    }

    pub(super) fn own_component(&mut self, name: u32, component: ValueId) -> Result<Id> {
        let variable = self.built_in_input(name, Kind::Unsigned, 3);
        let whole = self.load_pointer(variable, Kind::Unsigned, 3);
        let place = self.fixed(component)? as usize;
        Ok(self.pick(whole, &[place]).id)
    }

    pub(super) fn element<'b>(
        &self,
        signature: &'b [Signature],
        id: ValueId,
    ) -> Result<&'b Signature> {
        let id = self.fixed(id)?;
        signature
            .iter()
            .find(|element| element.id == id)
            .ok_or_else(|| Error::Undeclared(format!("element {id}")))
    }

    fn spot(&mut self, element: &Signature, row: ValueId, column: ValueId) -> Result<Spot> {
        let Some((first, place)) = element.place else {
            return Ok(match element.semantic {
                semantic::DEPTH | semantic::DEPTH_LESS_EQUAL | semantic::DEPTH_GREATER_EQUAL => {
                    Spot::Depth
                }
                semantic::COVERAGE => Spot::Coverage,
                semantic::STENCIL => Spot::Stencil,
                _ => Spot::Nowhere,
            });
        };
        let row = if let Some(row) = self.constant_number(row) {
            self.number(first + row as u32)
        } else {
            let (row, first) = (self.value(row)?, self.number(first));
            self.compute(op::I_ADD, Kind::Unsigned, 1, &[row, first]).id
        };
        Ok(Spot::Register {
            row,
            column: place + self.fixed(column)?,
        })
    }

    fn component_at(&mut self, array: Id, row: Id, column: u32) -> Id {
        let (scalar, column) = (self.float(1), self.number(column));
        self.chain(storage::PRIVATE, scalar, array, &[row, column])
    }

    fn read_register(&mut self, value: Value, wanted: Kind) -> Id {
        match wanted {
            Kind::Half => self.compute(op::F_CONVERT, wanted, 1, &[value.id]).id,
            Kind::Short => {
                let whole = self.cast(value, Kind::Unsigned);
                self.compute(op::U_CONVERT, wanted, 1, &[whole.id]).id
            }
            Kind::Bool => {
                let whole = self.cast(value, Kind::Unsigned);
                self.is_nonzero(whole).id
            }
            wanted => self.cast(value, wanted).id,
        }
    }

    pub(super) fn for_register(&mut self, value: Value, element: &Signature) -> Value {
        use crate::Component;
        match value.kind {
            Kind::Half => self.compute(op::F_CONVERT, Kind::Float, 1, &[value.id]),
            Kind::Short => {
                let (operation, kind) = if element.component() == Component::Signed {
                    (op::S_CONVERT, Kind::Unsigned)
                } else {
                    (op::U_CONVERT, Kind::Unsigned)
                };
                let whole = self.compute(operation, kind, 1, &[value.id]);
                self.cast(whole, Kind::Float)
            }
            Kind::Bool => {
                let whole = self.mask(value);
                self.cast(whole, Kind::Float)
            }
            _ => self.cast(value, Kind::Float),
        }
    }

    pub(super) fn load_input(&mut self, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        let entry = self.entry;
        let element = self.element(&entry.inputs, arguments[1])?;
        let Spot::Register { row, column } = self.spot(element, arguments[2], arguments[3])? else {
            if element.semantic == semantic::BARYCENTRICS {
                return self.barycentric(element.interpolation, arguments[3]);
            }
            return Ok(self.input_without_place(element, wanted));
        };
        let vertex = arguments
            .get(4)
            .copied()
            .filter(|_| matches!(self.stage, Stage::Geometry | Stage::Hull | Stage::Domain));
        let value = if let Some(vertex) = vertex {
            let vertex = self.value(vertex)?;
            let whole = self.load_vertex_row(vertex, element, arguments[2], false)?;
            self.pick(whole, &[column as usize])
        } else {
            let at = self.component_at(self.ports.inputs_array, row, column);
            self.load_pointer(at, Kind::Float, 1)
        };
        Ok(self.read_register(value, wanted))
    }

    fn load_vertex_row(
        &mut self,
        vertex: Id,
        element: &Signature,
        row: ValueId,
        is_output: bool,
    ) -> Result<Value> {
        if self.constant_number(row).is_some() {
            let register = self.fixed_row(element, row)?;
            return self.load_vertex(vertex, register, is_output);
        }
        let (first, _) = element.place.unwrap_or_default();
        let wanted = self.value(row)?;
        let mut chosen = self.load_vertex(vertex, first, is_output)?;
        for row in 1..element.rows {
            let other = self.load_vertex(vertex, first + row, is_output)?;
            let number = self.number(row);
            let is_wanted = self.compute(op::I_EQUAL, Kind::Bool, 1, &[wanted, number]);
            let operands = [is_wanted.id, other.id, chosen.id];
            chosen = self.compute(op::SELECT, Kind::Float, 4, &operands);
        }
        Ok(chosen)
    }

    fn fixed_row(&self, element: &Signature, row: ValueId) -> Result<u32> {
        let (first, _) = element.place.unwrap_or_default();
        Ok(first + self.fixed(row)?)
    }

    fn barycentric(&mut self, interpolation: u32, component: ValueId) -> Result<Id> {
        const ON_SCREEN: [u32; 3] = [4, 5, 7];
        let name = if ON_SCREEN.contains(&interpolation) {
            built_in::BARYCENTRICS_ON_SCREEN
        } else {
            built_in::BARYCENTRICS
        };
        let variable = self.built_in_input(name, Kind::Float, 3);
        let whole = self.load_pointer(variable, Kind::Float, 3);
        let place = self.fixed(component)? as usize;
        Ok(self.pick(whole, &[place]).id)
    }

    pub(super) fn load_corner(&mut self, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        let entry = self.entry;
        let element = self.element(&entry.inputs, arguments[1])?;
        let (_, column) = element.place.unwrap_or_default();
        let column = column + self.fixed(arguments[3])?;
        let vertex = self.value(arguments[4])?;
        let vertex = Value {
            id: vertex,
            kind: self.kind_of(arguments[4]),
            count: 1,
        };
        let vertex = self.cast(vertex, Kind::Unsigned);
        let whole = self.load_vertex_row(vertex.id, element, arguments[2], false)?;
        let value = self.pick(whole, &[column as usize]);
        Ok(self.read_register(value, wanted))
    }

    fn input_without_place(&mut self, element: &Signature, wanted: Kind) -> Id {
        if element.semantic == semantic::PRIMITIVE {
            return self.own_input(built_in::PRIMITIVE_ID).id;
        }
        self.wide_constant(wanted, 0)
    }

    pub(super) fn store_output(&mut self, arguments: &[ValueId], is_patch: bool) -> Result<()> {
        let entry = self.entry;
        let signature = if is_patch {
            &entry.patch
        } else {
            &entry.outputs
        };
        let element = self.element(signature, arguments[1])?;
        let spot = self.spot(element, arguments[2], arguments[3])?;
        let value = self.typed(arguments[4])?;
        let value = self.for_register(value, element);
        let to = match spot {
            Spot::Register { row, column } => {
                let array = if is_patch {
                    self.ports.patch_array
                } else {
                    self.ports.outputs_array
                };
                self.component_at(array, row, column)
            }
            Spot::Depth => self.ports.depth,
            Spot::Coverage => self.ports.coverage,
            Spot::Stencil => self.ports.stencil,
            Spot::Nowhere => return Ok(()),
        };
        self.build.emit(op::STORE, &[to, value.id]);
        Ok(())
    }

    pub(super) fn load_patch(&mut self, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        let entry = self.entry;
        let element = self.element(&entry.patch, arguments[1])?;
        let Spot::Register { row, column } = self.spot(element, arguments[2], arguments[3])? else {
            return Ok(self.wide_constant(wanted, 0));
        };
        let at = self.component_at(self.ports.patch_array, row, column);
        let value = self.load_pointer(at, Kind::Float, 1);
        Ok(self.read_register(value, wanted))
    }

    pub(super) fn load_made_point(&mut self, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        let entry = self.entry;
        let element = self.element(&entry.outputs, arguments[1])?;
        let (_, column) = element.place.unwrap_or_default();
        let column = column + self.fixed(arguments[3])?;
        let point = self.value(arguments[4])?;
        let whole = self.load_vertex_row(point, element, arguments[2], true)?;
        let value = self.pick(whole, &[column as usize]);
        Ok(self.read_register(value, wanted))
    }

    pub(super) fn interpolate_again(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        wanted: Kind,
    ) -> Result<Id> {
        const SNAPPED: u32 = 87;
        const AT_SAMPLE: u32 = 88;
        const STEPS: f32 = 16.0;
        self.needs(&[capability::INTERPOLATION_FUNCTION]);
        let entry = self.entry;
        let element = self.element(&entry.inputs, arguments[1])?;
        let register = self.fixed_row(element, arguments[2])?;
        let (_, column) = element.place.unwrap_or_default();
        let column = column + self.fixed(arguments[3])?;
        let variable = self
            .input_variable(register)
            .ok_or_else(|| Error::Undeclared(format!("v{register}")))?;
        let whole = match number {
            SNAPPED => {
                let offset = self.vector(&arguments[4..6])?;
                let offset = self.compute(op::CONVERT_S_TO_F, Kind::Float, 2, &[offset.id]);
                let steps = self.constant(Kind::Float, 2, STEPS.to_bits());
                let offset = self.compute(op::F_DIV, Kind::Float, 2, &[offset.id, steps.id]);
                let operands = [variable, offset.id];
                self.mathematics(math::INTERPOLATE_OFFSET, Kind::Float, 4, &operands)
            }
            AT_SAMPLE => {
                let sample = self.value(arguments[4])?;
                self.mathematics(
                    math::INTERPOLATE_SAMPLE,
                    Kind::Float,
                    4,
                    &[variable, sample],
                )
            }
            _ => self.mathematics(math::INTERPOLATE_CENTROID, Kind::Float, 4, &[variable]),
        };
        let value = self.pick(whole, &[column as usize]);
        Ok(self.read_register(value, wanted))
    }

    pub(super) fn emit_vertex(&mut self, number: u32, stream: ValueId) -> Result<()> {
        const EMIT: u32 = 97;
        const CUT: u32 = 98;
        let has_streams = self
            .adaptation
            .streams
            .iter()
            .any(|output| output.stream != 0);
        let stream = self.fixed(stream)?;
        let stream = self.number(stream);
        if number != CUT {
            self.flush_outputs()?;
            if has_streams {
                self.build.emit(op::EMIT_STREAM_VERTEX, &[stream]);
            } else {
                self.build.emit(op::EMIT_VERTEX, &[]);
            }
        }
        if number != EMIT {
            if has_streams {
                self.build.emit(op::END_STREAM_PRIMITIVE, &[stream]);
            } else {
                self.build.emit(op::END_PRIMITIVE, &[]);
            }
        }
        Ok(())
    }

    pub(super) fn discard(&mut self, condition: ValueId) -> Result<()> {
        self.needs_demotion();
        let condition = self.value(condition)?;
        let (yes, merge) = (self.build.id(), self.build.id());
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build
            .emit(op::BRANCH_CONDITIONAL, &[condition, yes, merge]);
        self.label(yes);
        self.build.emit(op::DEMOTE, &[]);
        self.branch(merge);
        self.label(merge);
        Ok(())
    }

    pub(super) fn coverage(&mut self) -> Id {
        let variable = self.sample_mask(storage::INPUT);
        let (zero, scalar) = (self.number(0), self.kind(Kind::Signed, 1));
        let at = self.chain(storage::INPUT, scalar, variable, &[zero]);
        let value = self.load_pointer(at, Kind::Signed, 1);
        self.cast(value, Kind::Unsigned).id
    }

    pub(super) fn inner_coverage(&mut self) -> Id {
        self.needs(&[capability::FULLY_COVERED]);
        let variable = self.built_in_input(built_in::FULLY_COVERED, Kind::Bool, 1);
        let is_covered = self.load_pointer(variable, Kind::Bool, 1).id;
        let (one, zero) = (self.number(1), self.number(0));
        self.compute(op::SELECT, Kind::Unsigned, 1, &[is_covered, one, zero])
            .id
    }

    pub(super) fn domain_place(&mut self, component: ValueId) -> Result<Id> {
        let variable = self.built_in_input(built_in::TESS_COORD, Kind::Float, 3);
        let whole = self.load_pointer(variable, Kind::Float, 3);
        let place = self.fixed(component)? as usize;
        Ok(self.pick(whole, &[place]).id)
    }
}
