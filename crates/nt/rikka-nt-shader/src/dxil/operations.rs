use super::Lowering;
use super::module::ValueId;
use super::resources::maker;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, math, op};
use crate::{Error, Result};

#[derive(Clone, Copy)]
enum Way {
    Plain(u16),
    Math(u32),
}

fn simple(number: u32) -> Option<(Way, usize)> {
    use Way::{Math, Plain};
    Some(match number {
        6 => (Math(math::F_ABS), 1),
        12 => (Math(math::COS), 1),
        13 => (Math(math::SIN), 1),
        14 => (Math(math::TAN), 1),
        15 => (Math(math::ACOS), 1),
        16 => (Math(math::ASIN), 1),
        17 => (Math(math::ATAN), 1),
        18 => (Math(math::COSH), 1),
        19 => (Math(math::SINH), 1),
        20 => (Math(math::TANH), 1),
        21 => (Math(math::EXP2), 1),
        22 => (Math(math::FRACT), 1),
        23 => (Math(math::LOG2), 1),
        24 => (Math(math::SQRT), 1),
        25 => (Math(math::INVERSE_SQRT), 1),
        26 => (Math(math::ROUND_EVEN), 1),
        27 => (Math(math::FLOOR), 1),
        28 => (Math(math::CEIL), 1),
        29 => (Math(math::TRUNC), 1),
        30 => (Plain(op::BIT_REVERSE), 1),
        35 => (Math(math::N_MAX), 2),
        36 => (Math(math::N_MIN), 2),
        37 => (Math(math::S_MAX), 2),
        38 => (Math(math::S_MIN), 2),
        39 => (Math(math::U_MAX), 2),
        40 => (Math(math::U_MIN), 2),
        47 => (Math(math::FMA), 3),
        _ => return None,
    })
}

impl Lowering<'_> {
    pub(super) fn define_parts(&mut self, result: ValueId, parts: &[Option<Id>]) {
        for (part, id) in (0u32..).zip(parts) {
            if let Some(id) = id {
                self.define_part((result, part), *id);
            }
        }
    }

    pub(super) fn operation(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        result: Option<ValueId>,
    ) -> Result<()> {
        if self.ray_operation(number, arguments, result)?
            || self.mesh_operation(number, arguments)?
        {
            return Ok(());
        }
        match number {
            maker::CREATE
            | maker::FOR_LIBRARY
            | maker::ANNOTATE
            | maker::FROM_BINDING
            | maker::FROM_HEAP => return Ok(()),
            59 => {
                let row = self.constant_row(arguments[1], arguments[2])?;
                return self.define_row(row, result);
            }
            60..=65 | 224 | 254 | 255 => return self.sample(number, arguments, result),
            66 => return self.load_texel(arguments, result),
            67 => return self.store_texel(arguments),
            68 => return self.load_buffer([arguments[1], arguments[2], arguments[3]], result),
            69 => {
                let mask = self.fixed(arguments[8])?;
                let place = [arguments[1], arguments[2], arguments[3]];
                return self.store_buffer(place, &arguments[4..8], mask);
            }
            72 => return self.measure(arguments[1], arguments[2], result),
            73 | 74 | 223 => return self.gather(number, arguments, result),
            225 => return self.store_sample(arguments),
            343 => return Ok(()),
            75 | 76 => return self.sample_position(number, arguments, result),
            139 => return self.load_buffer([arguments[1], arguments[2], arguments[3]], result),
            140 => {
                let mask = self.fixed(arguments[8])?;
                let place = [arguments[1], arguments[2], arguments[3]];
                return self.store_buffer(place, &arguments[4..8], mask);
            }
            5 => return self.store_output(arguments, false),
            106 => return self.store_output(arguments, true),
            80 => {
                self.synchronize(arguments[1])?;
                return Ok(());
            }
            244 | 245 => {
                self.synchronize_all();
                return Ok(());
            }
            174..=177 => return self.write_feedback(number, arguments),
            82 => return self.discard(arguments[1]),
            97..=99 => return self.emit_vertex(number, arguments[1]),
            _ => {}
        }
        let Some(result) = result else {
            return Err(Error::Unsupported(format!("operation {number}")));
        };
        if number == 116 {
            let parts = self.wave_ballot(arguments[1])?;
            self.define_parts(result, &parts.map(Some));
            return Ok(());
        }
        if number == 165 {
            let parts = self.wave_match(arguments[1])?;
            self.define_parts(result, &parts.map(Some));
            return Ok(());
        }
        if number == 219 {
            let parts = self.unpack_bytes(arguments, result)?;
            self.define_parts(result, &parts.map(Some));
            return Ok(());
        }
        if let Some(parts) = self.several(number, arguments, result)? {
            self.define_parts(result, &parts.map(Some));
            return Ok(());
        }
        let wanted = self.kind_of(result);
        let id = self.single(number, arguments, wanted)?;
        self.define(result, &[id]);
        Ok(())
    }

    fn define_row(&mut self, row: Value, result: Option<ValueId>) -> Result<()> {
        let Some(result) = result else {
            return Ok(());
        };
        let used = self.used_parts(result);
        let kind = self.kind_of_part((result, 0));
        let count = 128 / kind.bits();
        let mut parts = Vec::new();
        for part in 0..count {
            if used & 1 << part == 0 {
                parts.push(None);
                continue;
            }
            let part = part as usize;
            let id = match kind.bits() {
                64 => {
                    let pair = self.pick(row, &[part * 2, part * 2 + 1]);
                    self.compute(op::BITCAST, kind, 1, &[pair.id]).id
                }
                16 => {
                    let word = self.pick(row, &[part / 2]);
                    let pair = self.compute(op::BITCAST, kind, 2, &[word.id]);
                    self.pick(pair, &[part % 2]).id
                }
                _ => {
                    let word = self.pick(row, &[part]);
                    self.cast(word, kind).id
                }
            };
            parts.push(Some(id));
        }
        self.define_parts(result, &parts);
        Ok(())
    }

    fn several(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        result: ValueId,
    ) -> Result<Option<[Id; 2]>> {
        let kind = self.kind_of_part((result, 0));
        let split = |this: &mut Self, operation: u16, second: Kind| -> Result<[Id; 2]> {
            let operands = [this.value(arguments[1])?, this.value(arguments[2])?];
            let one = this.kind(kind, 1);
            let pair = this.build.kind(op::TYPE_STRUCT, &[one, one]);
            let both = this.build.value(operation, pair, &operands);
            let parts =
                [0, 1].map(|part| this.compute(op::COMPOSITE_EXTRACT, kind, 1, &[both, part]));
            let last = if second == Kind::Bool {
                this.is_nonzero(parts[1])
            } else {
                parts[1]
            };
            Ok([parts[0].id, last.id])
        };
        const HIGH: u32 = 1;
        Ok(Some(match number {
            41 | 42 if self.used_parts(result) & HIGH == 0 => {
                let operands = [self.value(arguments[1])?, self.value(arguments[2])?];
                let low = self.compute(op::I_MUL, kind, 1, &operands).id;
                [low, low]
            }
            41 | 42 => {
                let operation = if number == 41 {
                    op::S_MUL_EXTENDED
                } else {
                    op::U_MUL_EXTENDED
                };
                let [low, high] = split(self, operation, kind)?;
                [high, low]
            }
            43 => {
                let first = self.value(arguments[1])?;
                let second = self.value(arguments[2])?;
                let zero = self.wide_constant(kind, 0);
                let all = self.wide_constant(kind, u64::MAX);
                let is_zero = self.compute(op::I_EQUAL, Kind::Bool, 1, &[second, zero]);
                [op::U_DIV, op::U_MOD].map(|operation| {
                    let value = self.compute(operation, kind, 1, &[first, second]);
                    let operands = [is_zero.id, all, value.id];
                    self.compute(op::SELECT, kind, 1, &operands).id
                })
            }
            44 => split(self, op::I_ADD_CARRY, Kind::Bool)?,
            45 => split(self, op::I_SUB_BORROW, Kind::Bool)?,
            102 => {
                let value = self.value(arguments[1])?;
                let pair = self.compute(op::BITCAST, Kind::Unsigned, 2, &[value]);
                [0, 1].map(|part| self.pick(pair, &[part]).id)
            }
            _ => return Ok(None),
        }))
    }

    fn all_typed(&mut self, arguments: &[ValueId]) -> Result<Vec<Value>> {
        arguments
            .iter()
            .map(|argument| self.typed(*argument))
            .collect()
    }

    #[allow(clippy::too_many_lines)]
    fn single(&mut self, number: u32, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        if let Some((way, count)) = simple(number) {
            let operands: Vec<Id> = self
                .all_typed(&arguments[1..=count])?
                .iter()
                .map(|value| value.id)
                .collect();
            return Ok(match way {
                Way::Plain(operation) => self.compute(operation, wanted, 1, &operands),
                Way::Math(function) => self.mathematics(function, wanted, 1, &operands),
            }
            .id);
        }
        Ok(match number {
            4 => self.load_input(arguments, wanted)?,
            7 => {
                let value = self.value(arguments[1])?;
                let one = self.wide_constant(wanted, super::real_bits(wanted, 1.0));
                let zero = self.wide_constant(wanted, 0);
                self.mathematics(math::N_CLAMP, wanted, 1, &[value, zero, one])
                    .id
            }
            8..=11 => self.classify(number, arguments[1])?,
            31..=34 => self.count_bits(number, arguments[1])?,
            46 => {
                let parts = self.all_typed(&arguments[1..4])?;
                let product = self.compute(op::F_MUL, wanted, 1, &[parts[0].id, parts[1].id]);
                self.compute(op::F_ADD, wanted, 1, &[product.id, parts[2].id])
                    .id
            }
            48 | 49 => {
                let parts = self.all_typed(&arguments[1..4])?;
                let product = self.compute(op::I_MUL, wanted, 1, &[parts[0].id, parts[1].id]);
                self.compute(op::I_ADD, wanted, 1, &[product.id, parts[2].id])
                    .id
            }
            50 => self.sum_differences(arguments)?,
            51..=53 => self.bit_field(number, arguments)?,
            54..=56 => {
                let count = number as usize - 52;
                let first = self.vector(&arguments[1..=count])?;
                let second = self.vector(&arguments[1 + count..=2 * count])?;
                self.compute(op::DOT, wanted, 1, &[first.id, second.id]).id
            }
            70 => self.count_entry(arguments[1], arguments[2])?,
            71 => {
                let status = self.typed(arguments[1])?;
                self.is_nonzero(status).id
            }
            77 => self.number(1),
            78 => self.atomic(arguments)?,
            79 => self.exchange(arguments)?,
            81 => self.level_of_detail(arguments)?,
            83..=86 => {
                let operation = [
                    op::DPDX_COARSE,
                    op::DPDY_COARSE,
                    op::DPDX_FINE,
                    op::DPDY_FINE,
                ][number as usize - 83];
                self.needs(&[capability::DERIVATIVE_CONTROL]);
                let value = self.value(arguments[1])?;
                self.compute(operation, wanted, 1, &[value]).id
            }
            87..=89 => self.interpolate_again(number, arguments, wanted)?,
            90 => self.own_input(built_in::SAMPLE_ID).id,
            91 => self.coverage(),
            92 => self.inner_coverage(),
            93 => self.own_component(built_in::GLOBAL_INVOCATION_ID, arguments[1])?,
            94 => self.own_component(built_in::WORKGROUP_ID, arguments[1])?,
            95 => self.own_component(built_in::LOCAL_INVOCATION_ID, arguments[1])?,
            96 => self.own_input(built_in::LOCAL_INVOCATION_INDEX).id,
            100 | 107 => self.own_input(built_in::INVOCATION_ID).id,
            101 => {
                let pair = self.vector(&arguments[1..3])?;
                self.compute(op::BITCAST, wanted, 1, &[pair.id]).id
            }
            103 => self.load_made_point(arguments, wanted)?,
            104 => self.load_patch(arguments, wanted)?,
            105 => self.domain_place(arguments[1])?,
            108 => self.own_input(built_in::PRIMITIVE_ID).id,
            109 | 138 => self.number(0),
            110..=123 | 135 | 136 | 166 | 167 | 222 => self.wave(number, arguments, wanted)?,
            124..=129 => {
                let value = self.typed(arguments[1])?;
                self.cast(value, wanted).id
            }
            130 => {
                let value = self.value(arguments[1])?;
                let zero = self.real(0.0);
                let pair = [value, zero].map(|id| Value {
                    id,
                    kind: Kind::Float,
                    count: 1,
                });
                let both = self.join(&pair);
                self.mathematics(math::PACK_HALF, Kind::Unsigned, 1, &[both.id])
                    .id
            }
            131 => {
                let value = self.value(arguments[1])?;
                let both = self.mathematics(math::UNPACK_HALF, Kind::Float, 2, &[value]);
                self.pick(both, &[0]).id
            }
            132..=134 => {
                let operation = match number {
                    132 => op::F_CONVERT,
                    133 => op::CONVERT_F_TO_S,
                    _ => op::CONVERT_F_TO_U,
                };
                let value = self.value(arguments[1])?;
                self.compute(operation, wanted, 1, &[value]).id
            }
            162 => {
                let first = self.vector(&arguments[2..4])?;
                let second = self.vector(&arguments[4..6])?;
                let product = self.compute(op::DOT, first.kind, 1, &[first.id, second.id]);
                let product = if product.kind == wanted {
                    product
                } else {
                    self.compute(op::F_CONVERT, wanted, 1, &[product.id])
                };
                let sum = self.value(arguments[1])?;
                self.compute(op::F_ADD, wanted, 1, &[sum, product.id]).id
            }
            137 => self.load_corner(arguments, wanted)?,
            163 | 164 => {
                const PACKED_BYTES: u32 = 0;
                self.needs(&[capability::DOT, capability::PACKED_DOT]);
                let operation = if number == 163 { op::S_DOT } else { op::U_DOT };
                let (first, second) = (self.value(arguments[2])?, self.value(arguments[3])?);
                let operands = [first, second, PACKED_BYTES];
                let product = self.compute(operation, wanted, 1, &operands);
                let sum = self.value(arguments[1])?;
                self.compute(op::I_ADD, wanted, 1, &[sum, product.id]).id
            }
            220 => self.pack_bytes(arguments, wanted)?,
            221 => {
                self.needs_demotion();
                self.compute(op::IS_HELPER, Kind::Bool, 1, &[]).id
            }
            344 => self.wide_constant(Kind::Bool, 0),
            256 => self.first_drawn(built_in::BASE_VERTEX),
            257 => self.first_drawn(built_in::BASE_INSTANCE),
            number => return Err(Error::Unsupported(format!("operation {number}"))),
        })
    }

    fn first_drawn(&mut self, name: u32) -> Id {
        self.own_input(name).id
    }

    fn classify(&mut self, number: u32, value: ValueId) -> Result<Id> {
        let value = self.value(value)?;
        let mut is = |operation: u16| self.compute(operation, Kind::Bool, 1, &[value]).id;
        if number == 8 {
            return Ok(is(op::IS_NAN));
        }
        if number == 9 {
            return Ok(is(op::IS_INFINITE));
        }
        let either = [is(op::IS_NAN), is(op::IS_INFINITE)];
        let either = self.compute(op::LOGICAL_OR, Kind::Bool, 1, &either);
        Ok(self
            .compute(op::LOGICAL_NOT, Kind::Bool, 1, &[either.id])
            .id)
    }

    fn count_bits(&mut self, number: u32, value: ValueId) -> Result<Id> {
        const COUNT: u32 = 31;
        const FROM_BOTTOM: u32 = 32;
        const SIGNED_FROM_TOP: u32 = 34;
        let value = self.typed(value)?;
        if value.kind == Kind::Long {
            return Ok(self.count_long_bits(number, value));
        }
        let last_bit = value.kind.bits() - 1;
        let value = if value.kind == Kind::Short {
            let widen = if number == SIGNED_FROM_TOP {
                op::S_CONVERT
            } else {
                op::U_CONVERT
            };
            self.compute(widen, Kind::Unsigned, 1, &[value.id])
        } else {
            value
        };
        Ok(match number {
            COUNT => {
                self.compute(op::BIT_COUNT, Kind::Unsigned, 1, &[value.id])
                    .id
            }
            FROM_BOTTOM => {
                self.mathematics(math::FIND_LSB, Kind::Unsigned, 1, &[value.id])
                    .id
            }
            _ => {
                let function = if number == SIGNED_FROM_TOP {
                    math::FIND_S_MSB
                } else {
                    math::FIND_U_MSB
                };
                let bit = self.mathematics(function, Kind::Unsigned, 1, &[value.id]);
                let (last, none) = (self.number(last_bit), self.number(u32::MAX));
                let from_top = self.compute(op::I_SUB, Kind::Unsigned, 1, &[last, bit.id]);
                let is_none = self.compute(op::I_EQUAL, Kind::Bool, 1, &[bit.id, none]);
                let operands = [is_none.id, none, from_top.id];
                self.compute(op::SELECT, Kind::Unsigned, 1, &operands).id
            }
        })
    }

    fn count_long_bits(&mut self, number: u32, value: Value) -> Id {
        const COUNT: u32 = 31;
        const FROM_BOTTOM: u32 = 32;
        let words = self.compute(op::BITCAST, Kind::Unsigned, 2, &[value.id]);
        let [low, high] = [0, 1].map(|part| self.pick(words, &[part]).id);
        let half = self.number(32);
        let none = self.number(u32::MAX);
        if number == COUNT {
            let counts =
                [low, high].map(|word| self.compute(op::BIT_COUNT, Kind::Unsigned, 1, &[word]).id);
            return self.compute(op::I_ADD, Kind::Unsigned, 1, &counts).id;
        }
        let (function, near, far) = if number == FROM_BOTTOM {
            (math::FIND_LSB, low, high)
        } else {
            (math::FIND_U_MSB, high, low)
        };
        let mut find = |word: Id| {
            let bit = self.mathematics(function, Kind::Unsigned, 1, &[word]).id;
            let is_none = self.compute(op::I_EQUAL, Kind::Bool, 1, &[bit, none]).id;
            let place = if number == FROM_BOTTOM {
                bit
            } else {
                let last = self.number(31);
                self.compute(op::I_SUB, Kind::Unsigned, 1, &[last, bit]).id
            };
            (place, is_none)
        };
        let (near_place, near_is_none) = find(near);
        let (far_place, far_is_none) = find(far);
        let beyond = self.compute(op::I_ADD, Kind::Unsigned, 1, &[far_place, half]);
        let other = self.compute(
            op::SELECT,
            Kind::Unsigned,
            1,
            &[far_is_none, none, beyond.id],
        );
        let operands = [near_is_none, other.id, near_place];
        self.compute(op::SELECT, Kind::Unsigned, 1, &operands).id
    }

    fn bit_field(&mut self, number: u32, arguments: &[ValueId]) -> Result<Id> {
        const SIGNED: u32 = 51;
        const INSERTS: u32 = 53;
        let mask = self.number(31);
        let [width, offset] = [1, 2].map(|index| -> Result<Id> {
            let value = self.value(arguments[index])?;
            Ok(self
                .compute(op::BITWISE_AND, Kind::Unsigned, 1, &[value, mask])
                .id)
        });
        let (width, offset) = (width?, offset?);
        let value = self.value(arguments[3])?;
        let whole = self.number(32);
        let room = self.compute(op::I_SUB, Kind::Unsigned, 1, &[whole, offset]);
        let width = self.mathematics(math::U_MIN, Kind::Unsigned, 1, &[width, room.id]);
        if number == INSERTS {
            let into = self.value(arguments[4])?;
            let operands = [into, value, offset, width.id];
            return Ok(self
                .compute(op::BIT_FIELD_INSERT, Kind::Unsigned, 1, &operands)
                .id);
        }
        let operation = if number == SIGNED {
            op::BIT_FIELD_S_EXTRACT
        } else {
            op::BIT_FIELD_U_EXTRACT
        };
        let kind = if number == SIGNED {
            Kind::Signed
        } else {
            Kind::Unsigned
        };
        let value = Value {
            id: value,
            kind: Kind::Unsigned,
            count: 1,
        };
        let value = self.cast(value, kind);
        let field = self.compute(operation, kind, 1, &[value.id, offset, width.id]);
        Ok(self.cast(field, Kind::Unsigned).id)
    }

    fn sum_differences(&mut self, arguments: &[ValueId]) -> Result<Id> {
        let (reference, source) = (self.value(arguments[1])?, self.value(arguments[2])?);
        let mut sum = self.value(arguments[3])?;
        let (zero, eight) = (self.number(0), self.number(8));
        for byte in 0..4 {
            let offset = self.number(byte * 8);
            let [first, second] = [reference, source].map(|word| {
                self.compute(
                    op::BIT_FIELD_U_EXTRACT,
                    Kind::Unsigned,
                    1,
                    &[word, offset, eight],
                )
                .id
            });
            let most = self.mathematics(math::U_MAX, Kind::Unsigned, 1, &[first, second]);
            let least = self.mathematics(math::U_MIN, Kind::Unsigned, 1, &[first, second]);
            let apart = self.compute(op::I_SUB, Kind::Unsigned, 1, &[most.id, least.id]);
            let is_masked = self.compute(op::I_EQUAL, Kind::Bool, 1, &[first, zero]);
            let operands = [is_masked.id, zero, apart.id];
            let apart = self.compute(op::SELECT, Kind::Unsigned, 1, &operands);
            sum = self
                .compute(op::I_ADD, Kind::Unsigned, 1, &[sum, apart.id])
                .id;
        }
        Ok(sum)
    }

    fn pack_bytes(&mut self, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        const UNSIGNED: u32 = 1;
        const SIGNED: u32 = 2;
        let how = self.fixed(arguments[1])?;
        let mut packed = self.wide_constant(wanted, 0);
        for (byte, argument) in (0u32..).zip(&arguments[2..6]) {
            let mut value = self.typed(*argument)?;
            let limits = match how {
                UNSIGNED => Some((math::S_MAX, 0u64, math::S_MIN, 255u64)),
                SIGNED => Some((math::S_MAX, (-128i64) as u64, math::S_MIN, 127)),
                _ => None,
            };
            if let Some((raise, least, lower, most)) = limits {
                let least = self.wide_constant(value.kind, least);
                let most = self.wide_constant(value.kind, most);
                value = self.mathematics(raise, value.kind, 1, &[value.id, least]);
                value = self.mathematics(lower, value.kind, 1, &[value.id, most]);
            }
            if value.kind != Kind::Unsigned {
                value = self.compute(op::U_CONVERT, Kind::Unsigned, 1, &[value.id]);
            }
            let (offset, len) = (self.number(byte * 8), self.number(8));
            packed = self
                .compute(
                    op::BIT_FIELD_INSERT,
                    Kind::Unsigned,
                    1,
                    &[packed, value.id, offset, len],
                )
                .id;
        }
        Ok(packed)
    }

    fn unpack_bytes(&mut self, arguments: &[ValueId], result: ValueId) -> Result<[Id; 4]> {
        const SIGNED: u32 = 1;
        let is_signed = self.fixed(arguments[1])? == SIGNED;
        let packed = self.typed(arguments[2])?;
        let wanted = self.kind_of_part((result, 0));
        let (kind, extract, convert) = if is_signed {
            (Kind::Signed, op::BIT_FIELD_S_EXTRACT, op::S_CONVERT)
        } else {
            (Kind::Unsigned, op::BIT_FIELD_U_EXTRACT, op::U_CONVERT)
        };
        let packed = self.cast(packed, kind);
        let len = self.number(8);
        Ok([0, 8, 16, 24].map(|offset| {
            let offset = self.number(offset);
            let byte = self.compute(extract, kind, 1, &[packed.id, offset, len]);
            if wanted.bits() == kind.bits() {
                self.cast(byte, wanted).id
            } else {
                self.compute(convert, wanted, 1, &[byte.id]).id
            }
        }))
    }

    fn sample_position(
        &mut self,
        number: u32,
        arguments: &[ValueId],
        result: Option<ValueId>,
    ) -> Result<()> {
        const OF_TARGET: u32 = 76;
        let Some(result) = result else {
            return Ok(());
        };
        let (count, sample) = if number == OF_TARGET {
            (self.constant(Kind::Unsigned, 1, 1), arguments[1])
        } else {
            (self.sample_count(arguments[1])?, arguments[2])
        };
        let sample = self.typed(sample)?;
        let place = self.sample_place(count, sample);
        let parts = [0, 1].map(|part| Some(self.pick(place, &[part]).id));
        self.define_parts(result, &parts);
        Ok(())
    }

    fn synchronize(&mut self, how: ValueId) -> Result<()> {
        const WAITS_FOR_GROUP: u32 = 1;
        const VIEWS_EVERYWHERE: u32 = 2;
        const VIEWS: u32 = 4;
        const SHARED_MEMORY: u32 = 8;
        const ACQUIRE_RELEASE: u32 = 0x8;
        const BUFFERS: u32 = 0x40;
        const WORKGROUP_MEMORY: u32 = 0x100;
        const IMAGES: u32 = 0x800;
        const SCOPE_DEVICE: u32 = 1;
        const SCOPE_WORKGROUP: u32 = 2;
        let how = self.fixed(how)?;
        let mut order = ACQUIRE_RELEASE;
        if how & SHARED_MEMORY != 0 {
            order |= WORKGROUP_MEMORY;
        }
        if how & (VIEWS | VIEWS_EVERYWHERE) != 0 {
            order |= BUFFERS | IMAGES;
        }
        if order == ACQUIRE_RELEASE {
            order |= WORKGROUP_MEMORY;
        }
        let is_alone = self.stage.is_for_rays();
        if is_alone {
            order = ACQUIRE_RELEASE | BUFFERS | IMAGES;
        }
        let scope = if is_alone || how & VIEWS_EVERYWHERE != 0 {
            SCOPE_DEVICE
        } else {
            SCOPE_WORKGROUP
        };
        let [group, scope, order] =
            [SCOPE_WORKGROUP, scope, order].map(|number| self.number(number));
        if how & WAITS_FOR_GROUP != 0 && self.is_in_groups() {
            self.build.emit(op::CONTROL_BARRIER, &[group, scope, order]);
        } else {
            self.build.emit(op::MEMORY_BARRIER, &[scope, order]);
        }
        Ok(())
    }

    fn synchronize_all(&mut self) {
        const EVERYTHING: u32 = 0x8 | 0x40 | 0x100 | 0x800;
        const SCOPE_DEVICE: u32 = 1;
        const SCOPE_WORKGROUP: u32 = 2;
        let [group, scope, order] =
            [SCOPE_WORKGROUP, SCOPE_DEVICE, EVERYTHING].map(|number| self.number(number));
        if self.is_in_groups() {
            self.build.emit(op::CONTROL_BARRIER, &[group, scope, order]);
        } else {
            self.build.emit(op::MEMORY_BARRIER, &[scope, order]);
        }
    }
}
