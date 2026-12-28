use super::Lowering;
use super::code::{Argument, Query, source};
use super::memory::Place;
use super::module::{Type, ValueId};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, decoration, op, storage};
use crate::{Error, Result, Stage};

const CULLS_KINDS: u32 = 0x300;
const CANDIDATE: u32 = 0;
const COMMITTED: u32 = 1;
const COLUMNS: u32 = 4;
const AXES: usize = 3;

fn input_of(number: u32) -> Option<(u32, Kind, usize)> {
    use Kind::{Float, Unsigned};
    Some(match number {
        141 => (built_in::INSTANCE_CUSTOM_INDEX, Unsigned, 1),
        142 => (built_in::INSTANCE_ID, Unsigned, 1),
        143 => (built_in::HIT_KIND, Unsigned, 1),
        144 => (built_in::RAY_FLAGS, Unsigned, 1),
        145 => (built_in::LAUNCH_ID, Unsigned, AXES),
        146 => (built_in::LAUNCH_SIZE, Unsigned, AXES),
        147 => (built_in::WORLD_RAY_ORIGIN, Float, AXES),
        148 => (built_in::WORLD_RAY_DIRECTION, Float, AXES),
        149 => (built_in::OBJECT_RAY_ORIGIN, Float, AXES),
        150 => (built_in::OBJECT_RAY_DIRECTION, Float, AXES),
        153 => (built_in::RAY_LEAST_T, Float, 1),
        154 => (built_in::RAY_GREATEST_T, Float, 1),
        161 => (built_in::PRIMITIVE_ID, Unsigned, 1),
        213 => (built_in::RAY_GEOMETRY, Unsigned, 1),
        _ => return None,
    })
}

fn answer_of(number: u32) -> Option<(u16, Option<u32>, Kind, usize)> {
    use Kind::{Bool, Float, Unsigned};
    let (candidate, committed) = (Some(CANDIDATE), Some(COMMITTED));
    Some(match number {
        184 => (op::QUERY_HIT_TYPE, committed, Unsigned, 1),
        185 => (op::QUERY_HIT_TYPE, candidate, Unsigned, 1),
        191 => (op::QUERY_FRONT_FACE, candidate, Bool, 1),
        192 => (op::QUERY_FRONT_FACE, committed, Bool, 1),
        193 => (op::QUERY_BARYCENTRICS, candidate, Float, 2),
        194 => (op::QUERY_BARYCENTRICS, committed, Float, 2),
        195 => (op::QUERY_FLAGS, None, Unsigned, 1),
        196 => (op::QUERY_WORLD_ORIGIN, None, Float, AXES),
        197 => (op::QUERY_WORLD_DIRECTION, None, Float, AXES),
        198 => (op::QUERY_LEAST_T, None, Float, 1),
        199 => (op::QUERY_HIT_T, candidate, Float, 1),
        201 => (op::QUERY_INSTANCE_INDEX, candidate, Unsigned, 1),
        202 => (op::QUERY_INSTANCE_ID, candidate, Unsigned, 1),
        203 => (op::QUERY_GEOMETRY, candidate, Unsigned, 1),
        204 => (op::QUERY_PRIMITIVE, candidate, Unsigned, 1),
        205 => (op::QUERY_OBJECT_ORIGIN, candidate, Float, AXES),
        206 => (op::QUERY_OBJECT_DIRECTION, candidate, Float, AXES),
        207 => (op::QUERY_INSTANCE_INDEX, committed, Unsigned, 1),
        208 => (op::QUERY_INSTANCE_ID, committed, Unsigned, 1),
        209 => (op::QUERY_GEOMETRY, committed, Unsigned, 1),
        210 => (op::QUERY_PRIMITIVE, committed, Unsigned, 1),
        211 => (op::QUERY_OBJECT_ORIGIN, committed, Float, AXES),
        212 => (op::QUERY_OBJECT_DIRECTION, committed, Float, AXES),
        214 => (op::QUERY_CONTRIBUTION, candidate, Unsigned, 1),
        215 => (op::QUERY_CONTRIBUTION, committed, Unsigned, 1),
        _ => return None,
    })
}

impl Lowering<'_> {
    pub(super) fn ray_arguments(&mut self, function: u32) -> Result<Vec<Argument>> {
        let classes: &[u32] = match self.stage {
            Stage::Miss => &[storage::INCOMING_PAYLOAD],
            Stage::ClosestHit | Stage::AnyHit => {
                &[storage::INCOMING_PAYLOAD, storage::HIT_ATTRIBUTE]
            }
            Stage::Callable => &[storage::INCOMING_CALLABLE],
            _ => return Ok(Vec::new()),
        };
        let module = self.module;
        let Type::Function { takes, .. } = module.kind(module.functions[function as usize].kind)
        else {
            return Err(Error::Damaged("function"));
        };
        let mut arguments = Vec::new();
        for (class, pointer) in classes.iter().zip(takes) {
            let Type::Pointer { to, .. } = *module.kind(*pointer) else {
                return Err(Error::Damaged("function"));
            };
            let kind = self.memory_kind(to, false);
            let variable = self.handed(*class, kind);
            arguments.push(Argument::Place(Place::whole(*class, variable, to)));
        }
        Ok(arguments)
    }

    fn handed(&mut self, class: u32, kind: Id) -> Id {
        if let Some(known) = self.stage_state.handed.get(&(class, kind)) {
            return *known;
        }
        let variable = self.build.global(kind, class);
        if class != storage::HIT_ATTRIBUTE {
            let of_class = |known: &&(u32, Id)| known.0 == class;
            let location = self.stage_state.handed.keys().filter(of_class).count();
            self.build
                .decorate(variable, decoration::LOCATION, &[location as u32]);
        }
        self.stage_state.handed.insert((class, kind), variable);
        variable
    }

    pub(super) fn ray_operation(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        result: Option<ValueId>,
    ) -> Result<bool> {
        match number {
            155 => self.close(op::IGNORE_HIT),
            156 => self.close(op::TERMINATE_RAY),
            157 => self.trace(arguments)?,
            159 => self.call_shader(arguments)?,
            178 | 258 => self.make_query(arguments, result)?,
            179 => self.begin_query(arguments)?,
            181 | 182 => {
                let query = self.query(arguments[1])?.variable;
                let operation = if number == 181 {
                    op::QUERY_END
                } else {
                    op::QUERY_CONFIRM
                };
                self.build.emit(operation, &[query]);
            }
            183 => {
                let query = self.query(arguments[1])?.variable;
                let distance = self.value(arguments[2])?;
                self.build.emit(op::QUERY_GENERATE, &[query, distance]);
            }
            _ => {
                let made = match number {
                    158 => self.report_hit(arguments)?,
                    180 => {
                        let query = self.query(arguments[1])?.variable;
                        self.compute(op::QUERY_PROCEED, Kind::Bool, 1, &[query]).id
                    }
                    141..=154 | 161 | 213 => self.ray_input(number, arguments)?,
                    184..=212 | 214 | 215 => self.query_answer(number, arguments)?,
                    _ => return Ok(false),
                };
                if let Some(result) = result {
                    self.define(result, &[made]);
                }
            }
        }
        Ok(true)
    }

    fn hand_over(
        &mut self,
        address: ValueId,
        class: u32,
        operation: impl FnOnce(&mut Self, Id) -> Result<()>,
    ) -> Result<()> {
        let (value, kind) = self.load_whole(address)?;
        let variable = self.handed(class, kind);
        self.build.emit(op::STORE, &[variable, value]);
        operation(self, variable)?;
        let value = self.build.value(op::LOAD, kind, &[variable]);
        self.store_whole(address, value)
    }

    fn need_culling(&mut self, flags: ValueId) {
        let may_cull = |flags: u64| flags as u32 & CULLS_KINDS != 0;
        if self.constant_number(flags).is_some_and(may_cull) {
            self.needs(&[capability::RAY_CULLING]);
        }
    }

    fn trace(&mut self, arguments: &[ValueId]) -> Result<()> {
        const PAYLOAD: usize = 15;
        self.need_culling(arguments[2]);
        let scene = self.traced(arguments[1])?;
        let mut operands = vec![scene];
        for argument in &arguments[2..7] {
            operands.push(self.value(*argument)?);
        }
        operands.extend(self.ray(&arguments[7..PAYLOAD])?);
        self.hand_over(
            arguments[PAYLOAD],
            storage::PAYLOAD,
            |lowering, variable| {
                operands.push(variable);
                lowering.build.emit(op::TRACE_RAY, &operands);
                Ok(())
            },
        )
    }

    fn ray(&mut self, arguments: &[ValueId]) -> Result<[Id; 4]> {
        Ok([
            self.vector(&arguments[..3])?.id,
            self.value(arguments[3])?,
            self.vector(&arguments[4..7])?.id,
            self.value(arguments[7])?,
        ])
    }

    fn call_shader(&mut self, arguments: &[ValueId]) -> Result<()> {
        let index = self.value(arguments[1])?;
        self.hand_over(arguments[2], storage::CALLABLE, |lowering, variable| {
            lowering
                .build
                .emit(op::EXECUTE_CALLABLE, &[index, variable]);
            Ok(())
        })
    }

    fn report_hit(&mut self, arguments: &[ValueId]) -> Result<Id> {
        let (distance, kind) = (self.value(arguments[1])?, self.value(arguments[2])?);
        let (value, holds) = self.load_whole(arguments[3])?;
        let variable = self.handed(storage::HIT_ATTRIBUTE, holds);
        self.build.emit(op::STORE, &[variable, value]);
        Ok(self
            .compute(op::REPORT_HIT, Kind::Bool, 1, &[distance, kind])
            .id)
    }

    fn ray_input(&mut self, number: u32, arguments: &[ValueId]) -> Result<Id> {
        const OBJECT_TO_WORLD: u32 = 151;
        let Some((name, kind, count)) = input_of(number) else {
            let name = if number == OBJECT_TO_WORLD {
                built_in::OBJECT_TO_WORLD
            } else {
                built_in::WORLD_TO_OBJECT
            };
            let matrix = self.matrix();
            let variable = self.built_in(name, matrix, storage::INPUT);
            let (row, column) = (self.value(arguments[1])?, self.fixed(arguments[2])?);
            let (column, scalar) = (self.number(column), self.float(1));
            let at = self.chain(storage::INPUT, scalar, variable, &[column, row]);
            return Ok(self.load_pointer(at, Kind::Float, 1).id);
        };
        let variable = self.built_in_input(name, kind, count);
        let whole = self.load_pointer(variable, kind, count);
        if count == 1 {
            return Ok(whole.id);
        }
        let place = self.fixed(arguments[1])? as usize;
        Ok(self.pick(whole, &[place]).id)
    }

    fn matrix(&mut self) -> Id {
        let column = self.float(AXES);
        self.build.kind(op::TYPE_MATRIX, &[column, COLUMNS])
    }

    fn make_query(&mut self, arguments: &[ValueId], result: Option<ValueId>) -> Result<()> {
        self.needs(&[capability::RAY_QUERY]);
        self.need_culling(arguments[1]);
        let kind = self.build.kind(op::TYPE_RAY_QUERY, &[]);
        let real = self.float(1);
        let query = Query {
            variable: self.build.local(kind),
            flags: self.fixed(arguments[1])?,
            greatest: self.build.local(real),
        };
        if let Some(result) = result {
            self.frame.queries.insert(result, query);
        }
        Ok(())
    }

    fn query(&self, value: ValueId) -> Result<Query> {
        let (value, _) = source(self.function, value);
        self.frame
            .queries
            .get(&value)
            .copied()
            .ok_or_else(|| Error::UnsupportedOperand("ray query".to_owned()))
    }

    fn begin_query(&mut self, arguments: &[ValueId]) -> Result<()> {
        self.need_culling(arguments[3]);
        let query = self.query(arguments[1])?;
        let scene = self.traced(arguments[2])?;
        let (own, flags) = (self.number(query.flags), self.value(arguments[3])?);
        let flags = self.compute(op::BITWISE_OR, Kind::Unsigned, 1, &[own, flags]);
        let mask = self.value(arguments[4])?;
        let ray = self.ray(&arguments[5..13])?;
        let [.., greatest] = ray;
        self.build.emit(op::STORE, &[query.greatest, greatest]);
        let mut operands = vec![query.variable, scene, flags.id, mask];
        operands.extend(ray);
        self.build.emit(op::QUERY_BEGIN, &operands);
        Ok(())
    }

    fn query_answer(&mut self, number: u32, arguments: &[ValueId]) -> Result<Id> {
        const BOX_MAY_BE_LEFT_OUT: u32 = 190;
        const COMMITTED_T: u32 = 200;
        let query = self.query(arguments[1])?;
        let variable = query.variable;
        if number == BOX_MAY_BE_LEFT_OUT {
            let is_opaque = self.compute(op::QUERY_BOX_IS_OPAQUE, Kind::Bool, 1, &[variable]);
            return Ok(self
                .compute(op::LOGICAL_NOT, Kind::Bool, 1, &[is_opaque.id])
                .id);
        }
        if number == COMMITTED_T {
            return Ok(self.committed_distance(query));
        }
        let Some((operation, hit, kind, count)) = answer_of(number) else {
            return self.query_matrix(number, variable, arguments);
        };
        let mut operands = vec![variable];
        operands.extend(hit.map(|hit| self.number(hit)));
        let whole = self.compute(operation, kind, count, &operands);
        if count == 1 {
            return Ok(whole.id);
        }
        let place = self.fixed(arguments[2])? as usize;
        Ok(self.pick(whole, &[place]).id)
    }

    fn committed_distance(&mut self, query: Query) -> Id {
        let committed = self.number(COMMITTED);
        let operands = [query.variable, committed];
        let hit = self.compute(op::QUERY_HIT_TYPE, Kind::Unsigned, 1, &operands);
        let has_hit = self.is_nonzero(hit);
        let distance = self.compute(op::QUERY_HIT_T, Kind::Float, 1, &operands);
        let greatest = self.load_pointer(query.greatest, Kind::Float, 1);
        let operands = [has_hit.id, distance.id, greatest.id];
        self.compute(op::SELECT, Kind::Float, 1, &operands).id
    }

    fn query_matrix(&mut self, number: u32, query: Id, arguments: &[ValueId]) -> Result<Id> {
        let (operation, hit) = match number {
            186 => (op::QUERY_OBJECT_TO_WORLD, CANDIDATE),
            187 => (op::QUERY_WORLD_TO_OBJECT, CANDIDATE),
            188 => (op::QUERY_OBJECT_TO_WORLD, COMMITTED),
            189 => (op::QUERY_WORLD_TO_OBJECT, COMMITTED),
            number => return Err(Error::Unsupported(format!("operation {number}"))),
        };
        let (matrix, hit) = (self.matrix(), self.number(hit));
        let whole = self.build.value(operation, matrix, &[query, hit]);
        let (row, column) = (self.value(arguments[2])?, self.fixed(arguments[3])?);
        let column: Value =
            self.compute(op::COMPOSITE_EXTRACT, Kind::Float, AXES, &[whole, column]);
        Ok(self
            .compute(
                op::VECTOR_EXTRACT_DYNAMIC,
                Kind::Float,
                1,
                &[column.id, row],
            )
            .id)
    }
}
