use std::sync::atomic::{Ordering, fence};

use crate::cpu::{Cpu, Exclusive, Flags};
use crate::float;
use crate::memory::{
    compare_exchange, compare_exchange_pair, read, read_vector, update, write, write_vector,
};
use crate::op::{
    After, Atomic, Binary, BitField, Condition, Extend, FloatBinary, FloatUnary, LoadExtend, Logic,
    MoveWide, Op, Operand, Place, Rounding, Shift, ShiftKind, Unary,
};
use crate::system;
use crate::vector;

/// What comes after an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// The next one in memory.
    Next,
    /// The one at an address.
    Jump(u64),
    /// The kernel is called.
    Supervisor,
    Halt(u16),
    Break(u16),
    Undefined,
    /// The instructions around an address have changed.
    Invalidated(u64),
}

const LEN: u64 = 4;
const CACHE_LINE: u64 = 64;

const fn cut(wide: bool, value: u64) -> u64 {
    if wide { value } else { value as u32 as u64 }
}

const fn width(wide: bool) -> u32 {
    if wide { 64 } else { 32 }
}

pub(crate) const fn sign_extend(value: u64, bits: u32) -> u64 {
    let unused = 64 - bits;
    ((value << unused) as i64 >> unused) as u64
}

const fn extended(value: u64, extend: Extend) -> u64 {
    let bits = 8 << extend.size;
    if extend.is_signed {
        sign_extend(value, bits)
    } else if bits == 64 {
        value
    } else {
        value & ((1 << bits) - 1)
    }
}

const fn shifted(wide: bool, value: u64, shift: Shift) -> u64 {
    let by = shift.amount as u32;
    let value = cut(wide, value);
    let result = match (shift.kind, wide) {
        (ShiftKind::Left, _) => value << by,
        (ShiftKind::Right, _) => value >> by,
        (ShiftKind::Arithmetic, true) => (value as i64 >> by) as u64,
        (ShiftKind::Arithmetic, false) => (value as i32 >> by) as u32 as u64,
        (ShiftKind::Rotate, true) => value.rotate_right(by),
        (ShiftKind::Rotate, false) => (value as u32).rotate_right(by) as u64,
    };
    cut(wide, result)
}

/// Adds with a carry, and tells the flags of that.
fn add(wide: bool, left: u64, right: u64, carry: bool) -> (u64, Flags) {
    let (left, right) = (cut(wide, left), cut(wide, right));
    let sum = u128::from(left) + u128::from(right) + u128::from(carry);
    let result = cut(wide, sum as u64);
    let sign = width(wide) - 1;
    let flags = Flags::new(
        result >> sign & 1 != 0,
        result == 0,
        sum >> width(wide) != 0,
        ((left ^ result) & (right ^ result)) >> sign & 1 != 0,
    );
    (result, flags)
}

fn subtract(wide: bool, left: u64, right: u64) -> (u64, Flags) {
    add(wide, left, !right, true)
}

fn add_or_subtract(wide: bool, subtracts: bool, left: u64, right: u64) -> (u64, Flags) {
    match subtracts {
        true => subtract(wide, left, right),
        false => add(wide, left, right, false),
    }
}

fn logic(kind: Logic, left: u64, right: u64) -> u64 {
    match kind {
        Logic::And | Logic::AndSettingFlags => left & right,
        Logic::Or => left | right,
        Logic::Xor => left ^ right,
    }
}

fn logic_flags(wide: bool, value: u64) -> Flags {
    let sign = width(wide) - 1;
    Flags::new(value >> sign & 1 != 0, value == 0, false, false)
}

impl Flags {
    /// Whether a condition holds.
    #[must_use]
    pub const fn meet(self, condition: Condition) -> bool {
        let (n, z) = (self.negative != 0, self.zero != 0);
        let (c, v) = (self.carry != 0, self.overflow != 0);
        match condition {
            Condition::Equal => z,
            Condition::NotEqual => !z,
            Condition::CarrySet => c,
            Condition::CarryClear => !c,
            Condition::Negative => n,
            Condition::Positive => !n,
            Condition::Overflow => v,
            Condition::NoOverflow => !v,
            Condition::Higher => c && !z,
            Condition::LowerOrSame => !(c && !z),
            Condition::GreaterOrEqual => n == v,
            Condition::Less => n != v,
            Condition::Greater => !z && n == v,
            Condition::LessOrEqual => !(!z && n == v),
            Condition::Always | Condition::AlwaysToo => true,
        }
    }
}

impl Cpu {
    /// Finds the address of a place, and moves its base.
    fn locate(&mut self, place: Place) -> u64 {
        match place {
            Place::Offset { rn, offset } => self.get_or_stack(rn).wrapping_add_signed(offset),
            Place::Before { rn, offset } => {
                let address = self.get_or_stack(rn).wrapping_add_signed(offset);
                self.set_or_stack(rn, address);
                address
            }
            Place::After { rn, offset } => {
                let address = self.get_or_stack(rn);
                self.set_or_stack(rn, address.wrapping_add_signed(offset));
                address
            }
            Place::Indexed {
                rn,
                rm,
                extend,
                shift,
            } => {
                let index = extended(self.get(rm), extend) << shift;
                self.get_or_stack(rn).wrapping_add(index)
            }
        }
    }

    fn move_after(&mut self, rn: u8, after: After) {
        let by = match after {
            After::Stays => return,
            After::Moves(by) => by.into(),
            After::MovesBy(rm) => self.get(rm),
        };
        let address = self.get_or_stack(rn).wrapping_add(by);
        self.set_or_stack(rn, address);
    }

    /// Does what an instruction says, and tells what comes next. The program
    /// counter still names the instruction.
    ///
    /// # Safety
    ///
    /// Instructions read and write any memory of the process they name.
    pub unsafe fn execute(&mut self, op: &Op) -> Flow {
        unsafe {
            match *op {
                Op::Load { .. }
                | Op::Store { .. }
                | Op::StoreRelease { .. }
                | Op::LoadPair { .. }
                | Op::StorePair { .. }
                | Op::LoadLiteral { .. }
                | Op::LoadVector { .. }
                | Op::StoreVector { .. }
                | Op::LoadVectorPair { .. }
                | Op::StoreVectorPair { .. }
                | Op::LoadVectorLiteral { .. }
                | Op::Structures { .. }
                | Op::Lane { .. }
                | Op::Replicate { .. } => {
                    self.access(op);
                    Flow::Next
                }
                Op::LoadExclusive { .. }
                | Op::StoreExclusive { .. }
                | Op::Atomic { .. }
                | Op::CompareAndSwap { .. }
                | Op::CompareAndSwapPair { .. } => {
                    self.synchronize(op);
                    Flow::Next
                }
                Op::Vector(ref vector) => {
                    vector::execute(self, vector);
                    Flow::Next
                }
                Op::ZeroBlock { rt } => {
                    let start = self.get(rt) & !(CACHE_LINE - 1);
                    std::ptr::write_bytes(start as *mut u8, 0, CACHE_LINE as usize);
                    Flow::Next
                }
                _ => self.compute(op),
            }
        }
    }

    fn compute(&mut self, op: &Op) -> Flow {
        match *op {
            Op::Undefined => return Flow::Undefined,
            Op::Nothing => {}
            Op::Address {
                rd,
                is_page,
                offset,
            } => {
                let from = if is_page { self.pc & !0xfff } else { self.pc };
                self.set(rd, from.wrapping_add_signed(offset));
            }
            Op::AddConstant {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                value,
            } => {
                let left = self.get_or_stack(rn);
                let (result, flags) = add_or_subtract(wide, subtracts, left, value);
                if sets_flags {
                    self.flags = flags;
                    self.set(rd, result);
                } else {
                    self.set_or_stack(rd, result);
                }
            }
            Op::LogicConstant {
                wide,
                logic: kind,
                rd,
                rn,
                value,
            } => {
                let result = cut(wide, logic(kind, self.get(rn), value));
                if kind == Logic::AndSettingFlags {
                    self.flags = logic_flags(wide, result);
                    self.set(rd, result);
                } else {
                    self.set_or_stack(rd, result);
                }
            }
            Op::MoveWide {
                wide,
                kind,
                rd,
                value,
                shift,
            } => {
                let value = u64::from(value) << shift;
                let result = match kind {
                    MoveWide::Inverted => !value,
                    MoveWide::Zeroing => value,
                    MoveWide::Keeping => self.get(rd) & !(0xffff << shift) | value,
                };
                self.set(rd, cut(wide, result));
            }
            Op::BitField {
                wide,
                kind,
                rd,
                rn,
                rotation,
                last,
            } => {
                let result = bit_field(wide, kind, self.get(rd), self.get(rn), rotation, last);
                self.set(rd, result);
            }
            Op::Extract {
                wide,
                rd,
                rn,
                rm,
                from,
            } => {
                let (high, low) = (self.get(rn), self.get(rm));
                let result = match wide {
                    true => ((u128::from(high) << 64 | u128::from(low)) >> from) as u64,
                    false => cut(false, (high << 32 | cut(false, low)) >> from),
                };
                self.set(rd, result);
            }
            Op::Logic {
                wide,
                logic: kind,
                inverts,
                rd,
                rn,
                rm,
                shift,
            } => {
                let right = shifted(wide, self.get(rm), shift);
                let right = if inverts { !right } else { right };
                let result = cut(wide, logic(kind, self.get(rn), right));
                if kind == Logic::AndSettingFlags {
                    self.flags = logic_flags(wide, result);
                }
                self.set(rd, result);
            }
            Op::Add {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                rm,
                shift,
            } => {
                let right = shifted(wide, self.get(rm), shift);
                let (result, flags) = add_or_subtract(wide, subtracts, self.get(rn), right);
                if sets_flags {
                    self.flags = flags;
                }
                self.set(rd, result);
            }
            Op::AddExtended {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                rm,
                extend,
                shift,
            } => {
                let right = extended(self.get(rm), extend) << shift;
                let left = self.get_or_stack(rn);
                let (result, flags) = add_or_subtract(wide, subtracts, left, right);
                if sets_flags {
                    self.flags = flags;
                    self.set(rd, result);
                } else {
                    self.set_or_stack(rd, result);
                }
            }
            Op::AddCarry {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                rm,
            } => {
                let right = self.get(rm);
                let right = if subtracts { !right } else { right };
                let (result, flags) = add(wide, self.get(rn), right, self.flags.carry != 0);
                if sets_flags {
                    self.flags = flags;
                }
                self.set(rd, result);
            }
            Op::CompareIf {
                wide,
                subtracts,
                rn,
                with,
                condition,
                otherwise,
            } => {
                let right = match with {
                    Operand::Register(rm) => self.get(rm),
                    Operand::Constant(value) => value.into(),
                };
                self.flags = match self.flags.meet(condition) {
                    true => add_or_subtract(wide, subtracts, self.get(rn), right).1,
                    false => Flags::from_bits(otherwise),
                };
            }
            Op::Select {
                wide,
                rd,
                rn,
                rm,
                condition,
                inverts,
                increments,
            } => {
                let result = if self.flags.meet(condition) {
                    self.get(rn)
                } else {
                    let value = self.get(rm);
                    let value = if inverts { !value } else { value };
                    value.wrapping_add(increments.into())
                };
                self.set(rd, cut(wide, result));
            }
            Op::Unary { wide, kind, rd, rn } => {
                self.set(rd, unary(wide, kind, self.get(rn)));
            }
            Op::Binary {
                wide,
                kind,
                rd,
                rn,
                rm,
            } => self.set(rd, binary(wide, kind, self.get(rn), self.get(rm))),
            Op::Crc {
                size,
                is_castagnoli,
                rd,
                rn,
                rm,
            } => {
                let result = crc(is_castagnoli, self.get(rn) as u32, self.get(rm), size);
                self.set(rd, result.into());
            }
            Op::MultiplyAdd {
                wide,
                subtracts,
                rd,
                rn,
                rm,
                ra,
            } => {
                let product = self.get(rn).wrapping_mul(self.get(rm));
                self.set(rd, cut(wide, accumulate(subtracts, self.get(ra), product)));
            }
            Op::MultiplyAddLong {
                is_signed,
                subtracts,
                rd,
                rn,
                rm,
                ra,
            } => {
                let word = Extend { size: 2, is_signed };
                let (left, right) = (self.get(rn), self.get(rm));
                let product = extended(left, word).wrapping_mul(extended(right, word));
                self.set(rd, accumulate(subtracts, self.get(ra), product));
            }
            Op::MultiplyHigh {
                is_signed,
                rd,
                rn,
                rm,
            } => {
                let (left, right) = (self.get(rn), self.get(rm));
                let product = match is_signed {
                    true => (i128::from(left as i64) * i128::from(right as i64)) as u128,
                    false => u128::from(left) * u128::from(right),
                };
                self.set(rd, (product >> 64) as u64);
            }
            Op::ReadSystem { rt, register } => {
                let value = system::read(self, register);
                self.set(rt, value);
            }
            Op::WriteSystem { rt, register } => system::write(self, register, self.get(rt)),
            Op::Barrier => fence(Ordering::SeqCst),
            Op::ClearExclusive => self.exclusive.address = Exclusive::NOWHERE,
            Op::InvalidateInstructions { rt } => return Flow::Invalidated(self.get(rt)),
            Op::Branch { .. }
            | Op::BranchIf { .. }
            | Op::CompareAndBranch { .. }
            | Op::TestAndBranch { .. }
            | Op::BranchTo { .. }
            | Op::Supervisor
            | Op::Halt(_)
            | Op::Break(_) => return self.go(op),
            _ => self.compute_float(op),
        }
        Flow::Next
    }

    fn go(&mut self, op: &Op) -> Flow {
        let next = self.pc.wrapping_add(LEN);
        let to = |offset: i64, is_taken: bool| match is_taken {
            true => Flow::Jump(self.pc.wrapping_add_signed(offset)),
            false => Flow::Next,
        };
        match *op {
            Op::Branch { links, offset } => {
                let flow = to(offset, true);
                if links {
                    self.x[30] = next;
                }
                flow
            }
            Op::BranchIf { condition, offset } => to(offset, self.flags.meet(condition)),
            Op::CompareAndBranch {
                wide,
                if_zero,
                rt,
                offset,
            } => to(offset, (cut(wide, self.get(rt)) == 0) == if_zero),
            Op::TestAndBranch {
                bit,
                if_zero,
                rt,
                offset,
            } => to(offset, (self.get(rt) >> bit & 1 == 0) == if_zero),
            Op::BranchTo { rn, links, .. } => {
                let target = self.get(rn);
                if links {
                    self.x[30] = next;
                }
                Flow::Jump(target)
            }
            Op::Supervisor => Flow::Supervisor,
            Op::Halt(number) => Flow::Halt(number),
            Op::Break(number) => Flow::Break(number),
            _ => Flow::Undefined,
        }
    }

    fn set_vector(&mut self, register: u8, value: u64) {
        self.v[usize::from(register)] = value.into();
    }

    fn compute_float(&mut self, op: &Op) {
        let v = |register: u8| self.v[usize::from(register)] as u64;
        match *op {
            Op::FloatConstant { rd, bits, .. } => self.set_vector(rd, bits),
            Op::FloatUnary { size, kind, rd, rn } => {
                let value = v(rn);
                let result = match kind {
                    FloatUnary::Move => size.cut(value),
                    FloatUnary::Absolute => size.cut(value) & !size.sign(),
                    FloatUnary::Negate => size.cut(value) ^ size.sign(),
                    FloatUnary::SquareRoot => float::square_root(size, value),
                    FloatUnary::Round(rounding) => {
                        float::round(size, value, self.rounding(rounding))
                    }
                };
                self.set_vector(rd, result);
            }
            Op::FloatConvert { from, to, rd, rn } => {
                self.set_vector(rd, float::convert(from, to, v(rn)));
            }
            Op::FloatBinary {
                size,
                kind,
                rd,
                rn,
                rm,
            } => {
                let (left, right) = (v(rn), v(rm));
                let result = match kind {
                    FloatBinary::Multiply => float::multiply(size, left, right),
                    FloatBinary::Divide => float::divide(size, left, right),
                    FloatBinary::Add => float::add(size, left, right),
                    FloatBinary::Subtract => float::subtract(size, left, right),
                    FloatBinary::Max => float::max(size, left, right),
                    FloatBinary::Min => float::min(size, left, right),
                    FloatBinary::MaxNumber => float::max_number(size, left, right),
                    FloatBinary::MinNumber => float::min_number(size, left, right),
                    FloatBinary::NegateMultiply => float::multiply(size, left, right) ^ size.sign(),
                };
                self.set_vector(rd, result);
            }
            Op::FloatFused {
                size,
                negates_product,
                negates_sum,
                rd,
                rn,
                rm,
                ra,
            } => {
                let sign = |negates: bool| if negates { size.sign() } else { 0 };
                let (left, sum) = (v(rn) ^ sign(negates_product), v(ra) ^ sign(negates_sum));
                self.set_vector(rd, float::multiply_add(size, sum, left, v(rm)));
            }
            Op::FloatCompare { size, rn, rm } => {
                self.flags = float::compare(size, v(rn), rm.map_or(0, v));
            }
            Op::FloatCompareIf {
                size,
                rn,
                rm,
                condition,
                otherwise,
            } => {
                self.flags = match self.flags.meet(condition) {
                    true => float::compare(size, v(rn), v(rm)),
                    false => Flags::from_bits(otherwise),
                };
            }
            Op::FloatSelect {
                size,
                rd,
                rn,
                rm,
                condition,
            } => {
                let from = if self.flags.meet(condition) { rn } else { rm };
                self.set_vector(rd, size.cut(v(from)));
            }
            Op::FloatToInteger {
                size,
                wide,
                is_signed,
                rounding,
                fraction,
                rd,
                rn,
            } => {
                let rounding = self.rounding(rounding);
                let bits = width(wide);
                let value =
                    float::to_integer(size, v(rn), bits, is_signed, rounding, fraction.into());
                self.set(rd, cut(wide, value));
            }
            Op::IntegerToFloat {
                size,
                wide,
                is_signed,
                fraction,
                rd,
                rn,
            } => {
                let value = match (wide, is_signed) {
                    (false, true) => sign_extend(self.get(rn), 32),
                    _ => cut(wide, self.get(rn)),
                };
                let result = float::from_integer(size, value, is_signed, fraction.into());
                self.set_vector(rd, result);
            }
            Op::MoveToVector { size, high, rd, rn } => {
                let value = self.get(rn);
                match high {
                    true => {
                        let place = &mut self.v[usize::from(rd)];
                        *place = u128::from(*place as u64) | u128::from(value) << 64;
                    }
                    false => self.set_vector(rd, value & float::mask(size)),
                }
            }
            Op::MoveFromVector { size, high, rd, rn } => {
                let whole = self.v[usize::from(rn)];
                let value = if high {
                    (whole >> 64) as u64
                } else {
                    whole as u64
                };
                self.set(rd, value & float::mask(size));
            }
            _ => {}
        }
    }

    pub(crate) fn rounding(&self, rounding: Rounding) -> Rounding {
        match (rounding, self.fpcr >> 22 & 3) {
            (Rounding::Current, 0) => Rounding::Nearest,
            (Rounding::Current, 1) => Rounding::Up,
            (Rounding::Current, 2) => Rounding::Down,
            (Rounding::Current, _) => Rounding::TowardZero,
            (rounding, _) => rounding,
        }
    }

    unsafe fn access(&mut self, op: &Op) {
        let half = |address: u64, size: u8| address.wrapping_add(1 << size);
        unsafe {
            match *op {
                Op::Load {
                    size,
                    extend,
                    rt,
                    place,
                } => {
                    let value = read(self.locate(place), size);
                    let bits = 8 << size;
                    let value = match extend {
                        LoadExtend::Zero => value,
                        LoadExtend::SignToWord => cut(false, sign_extend(value, bits)),
                        LoadExtend::SignToWhole => sign_extend(value, bits),
                    };
                    self.set(rt, value);
                }
                Op::Store { size, rt, place } => {
                    let value = self.get(rt);
                    write(self.locate(place), size, value);
                }
                Op::StoreRelease { size, rt, place } => {
                    let value = self.get(rt);
                    write(self.locate(place), size, value);
                    fence(Ordering::SeqCst);
                }
                Op::LoadPair {
                    size,
                    is_signed,
                    rt,
                    rt2,
                    place,
                } => {
                    let address = self.locate(place);
                    for (rt, address) in [(rt, address), (rt2, half(address, size))] {
                        let value = read(address, size);
                        let value = if is_signed {
                            sign_extend(value, 32)
                        } else {
                            value
                        };
                        self.set(rt, value);
                    }
                }
                Op::StorePair {
                    size,
                    rt,
                    rt2,
                    place,
                } => {
                    let values = [self.get(rt), self.get(rt2)];
                    let address = self.locate(place);
                    write(address, size, values[0]);
                    write(half(address, size), size, values[1]);
                }
                Op::LoadLiteral {
                    size,
                    is_signed,
                    rt,
                    offset,
                } => {
                    let value = read(self.pc.wrapping_add_signed(offset), size);
                    self.set(
                        rt,
                        if is_signed {
                            sign_extend(value, 32)
                        } else {
                            value
                        },
                    );
                }
                Op::LoadVector { size, rt, place } => {
                    self.v[usize::from(rt)] = read_vector(self.locate(place), size);
                }
                Op::StoreVector { size, rt, place } => {
                    write_vector(self.locate(place), size, self.v[usize::from(rt)]);
                }
                Op::LoadVectorPair {
                    size,
                    rt,
                    rt2,
                    place,
                } => {
                    let address = self.locate(place);
                    self.v[usize::from(rt)] = read_vector(address, size);
                    self.v[usize::from(rt2)] = read_vector(half(address, size), size);
                }
                Op::StoreVectorPair {
                    size,
                    rt,
                    rt2,
                    place,
                } => {
                    let address = self.locate(place);
                    write_vector(address, size, self.v[usize::from(rt)]);
                    write_vector(half(address, size), size, self.v[usize::from(rt2)]);
                }
                Op::LoadVectorLiteral { size, rt, offset } => {
                    let address = self.pc.wrapping_add_signed(offset);
                    self.v[usize::from(rt)] = read_vector(address, size);
                }
                _ => self.access_structures(op),
            }
        }
    }

    unsafe fn access_structures(&mut self, op: &Op) {
        let register = |rt: u8, by: usize| (usize::from(rt) + by) % 32;
        match *op {
            Op::Structures {
                loads,
                full,
                size,
                repeats,
                parts,
                rt,
                rn,
                after,
            } => {
                let mut address = self.get_or_stack(rn);
                let lanes = if full { 16 } else { 8 } >> size;
                let (repeats, parts) = (usize::from(repeats), usize::from(parts));
                if loads {
                    for by in 0..repeats * parts {
                        self.v[register(rt, by)] = 0;
                    }
                }
                for repeat in 0..repeats {
                    for lane in 0..lanes {
                        for part in 0..parts {
                            let at = register(rt, repeat + part);
                            unsafe { self.access_lane(loads, size, at, lane, address) };
                            address = address.wrapping_add(1 << size);
                        }
                    }
                }
                self.move_after(rn, after);
            }
            Op::Lane {
                loads,
                size,
                index,
                parts,
                rt,
                rn,
                after,
            } => {
                let address = self.get_or_stack(rn);
                for part in 0..usize::from(parts) {
                    let at = register(rt, part);
                    let address = address.wrapping_add((part as u64) << size);
                    unsafe { self.access_lane(loads, size, at, index.into(), address) };
                }
                self.move_after(rn, after);
            }
            Op::Replicate {
                full,
                size,
                parts,
                rt,
                rn,
                after,
            } => {
                let address = self.get_or_stack(rn);
                for part in 0..usize::from(parts) {
                    let address = address.wrapping_add((part as u64) << size);
                    let value = unsafe { read(address, size) };
                    self.v[register(rt, part)] = vector::replicate(value, size, full);
                }
                self.move_after(rn, after);
            }
            _ => {}
        }
    }

    unsafe fn access_lane(
        &mut self,
        loads: bool,
        size: u8,
        register: usize,
        lane: usize,
        address: u64,
    ) {
        let place = &mut self.v[register];
        unsafe {
            match loads {
                true => vector::set(place, size, lane, read(address, size)),
                false => write(address, size, vector::get(*place, size, lane)),
            }
        }
    }

    unsafe fn synchronize(&mut self, op: &Op) {
        match *op {
            Op::LoadExclusive { size, rt, rt2, rn } => {
                let address = self.get_or_stack(rn);
                let (low, high) = unsafe {
                    match (rt2, size) {
                        (Some(_), 3) => {
                            let whole = compare_exchange_pair(address, 0, 0);
                            (whole as u64, (whole >> 64) as u64)
                        }
                        (Some(_), _) => {
                            let whole = read(address, 3);
                            (cut(false, whole), whole >> 32)
                        }
                        (None, size) => (read(address, size), 0),
                    }
                };
                self.exclusive = Exclusive { address, low, high };
                self.set(rt, low);
                if let Some(rt2) = rt2 {
                    self.set(rt2, high);
                }
            }
            Op::StoreExclusive {
                size,
                rs,
                rt,
                rt2,
                rn,
            } => {
                let address = self.get_or_stack(rn);
                let Exclusive {
                    address: seen,
                    low,
                    high,
                } = std::mem::replace(
                    &mut self.exclusive,
                    Exclusive {
                        address: Exclusive::NOWHERE,
                        low: 0,
                        high: 0,
                    },
                );
                let value = self.get(rt);
                let is_stored = seen == address
                    && unsafe {
                        match (rt2, size) {
                            (Some(rt2), 3) => {
                                let join =
                                    |low: u64, high: u64| u128::from(low) | u128::from(high) << 64;
                                let expected = join(low, high);
                                let new = join(value, self.get(rt2));
                                compare_exchange_pair(address, expected, new) == expected
                            }
                            (Some(rt2), _) => {
                                let expected = low | high << 32;
                                let new = cut(false, value) | self.get(rt2) << 32;
                                compare_exchange(address, 3, expected, new) == expected
                            }
                            (None, size) => compare_exchange(address, size, low, value) == low,
                        }
                    };
                self.set(rs, (!is_stored).into());
            }
            Op::Atomic {
                size,
                kind,
                rs,
                rt,
                rn,
            } => {
                let address = self.get_or_stack(rn);
                let value = self.get(rs) & float::mask(size);
                let before = unsafe { update(address, size, |now| atomic(kind, size, now, value)) };
                self.set(rt, before);
            }
            Op::CompareAndSwap { size, rs, rt, rn } => {
                let address = self.get_or_stack(rn);
                let expected = self.get(rs) & float::mask(size);
                let before = unsafe { compare_exchange(address, size, expected, self.get(rt)) };
                self.set(rs, before);
            }
            Op::CompareAndSwapPair { size, rs, rt, rn } => {
                let address = self.get_or_stack(rn);
                let pair = |first: u8| [self.get(first), self.get(first | 1)];
                let (expected, new) = (pair(rs), pair(rt));
                let (low, high) = unsafe {
                    if size == 3 {
                        let join = |[low, high]: [u64; 2]| u128::from(low) | u128::from(high) << 64;
                        let before = compare_exchange_pair(address, join(expected), join(new));
                        (before as u64, (before >> 64) as u64)
                    } else {
                        let join = |[low, high]: [u64; 2]| cut(false, low) | high << 32;
                        let before = compare_exchange(address, 3, join(expected), join(new));
                        (cut(false, before), before >> 32)
                    }
                };
                self.set(rs, low);
                self.set(rs | 1, high);
            }
            _ => {}
        }
    }
}

fn atomic(kind: Atomic, size: u8, now: u64, value: u64) -> u64 {
    let bits = 8 << size;
    let signed = |value: u64| sign_extend(value, bits) as i64;
    match kind {
        Atomic::Add => now.wrapping_add(value),
        Atomic::Clear => now & !value,
        Atomic::Xor => now ^ value,
        Atomic::Set => now | value,
        Atomic::MaxSigned => signed(now).max(signed(value)) as u64,
        Atomic::MinSigned => signed(now).min(signed(value)) as u64,
        Atomic::MaxUnsigned => now.max(value),
        Atomic::MinUnsigned => now.min(value),
        Atomic::Swap => value,
    }
}

fn accumulate(subtracts: bool, sum: u64, product: u64) -> u64 {
    match subtracts {
        true => sum.wrapping_sub(product),
        false => sum.wrapping_add(product),
    }
}

fn bit_field(wide: bool, kind: BitField, before: u64, from: u64, rotation: u8, last: u8) -> u64 {
    let bits = width(wide);
    let from = cut(wide, from);
    let (rotation, last) = (u32::from(rotation), u32::from(last));
    let mask = |len: u32| u64::MAX >> (64 - len);
    let (field, len, at) = if last >= rotation {
        let len = last - rotation + 1;
        (from >> rotation & mask(len), len, 0)
    } else {
        let len = last + 1;
        (from & mask(len), len, bits - rotation)
    };
    let result = match kind {
        BitField::Unsigned => field << at,
        BitField::Signed => sign_extend(field, len) << at,
        BitField::Inserting => before & !(mask(len) << at) | field << at,
    };
    cut(wide, result)
}

fn unary(wide: bool, kind: Unary, value: u64) -> u64 {
    let unused = 64 - width(wide);
    match kind {
        Unary::ReverseBits => cut(wide, value).reverse_bits() >> unused,
        Unary::ReverseBytes(group) => {
            let groups = (0..8 >> group).map(|index| {
                let bits = 8 << group;
                let part = value >> (index * bits) & (u64::MAX >> (64 - bits));
                (part.swap_bytes() >> (64 - bits)) << (index * bits)
            });
            cut(wide, groups.fold(0, |all, part| all | part))
        }
        Unary::LeadingZeros => u64::from(cut(wide, value).leading_zeros() - unused),
        Unary::LeadingSigns => {
            let value = if wide { value } else { sign_extend(value, 32) } as i64;
            let same = (value ^ (value >> 63)) as u64;
            u64::from(same.leading_zeros() - unused - 1)
        }
    }
}

fn binary(wide: bool, kind: Binary, left: u64, right: u64) -> u64 {
    let (left, right) = (cut(wide, left), cut(wide, right));
    let by = (right % u64::from(width(wide))) as u8;
    let shift = |kind| shifted(wide, left, Shift { kind, amount: by });
    match kind {
        Binary::DivideUnsigned => left.checked_div(right).unwrap_or(0),
        Binary::DivideSigned if right == 0 => 0,
        Binary::DivideSigned if wide => (left as i64).wrapping_div(right as i64) as u64,
        Binary::DivideSigned => (left as i32).wrapping_div(right as i32) as u32 as u64,
        Binary::ShiftLeft => shift(ShiftKind::Left),
        Binary::ShiftRight => shift(ShiftKind::Right),
        Binary::ShiftArithmetic => shift(ShiftKind::Arithmetic),
        Binary::Rotate => shift(ShiftKind::Rotate),
    }
}

/// Goes on with a checksum over the bytes of a value.
pub(crate) fn crc(is_castagnoli: bool, start: u32, value: u64, size: u8) -> u32 {
    let polynomial = if is_castagnoli {
        0x82f6_3b78
    } else {
        0xedb8_8320
    };
    let bytes = value.to_le_bytes();
    let step = |crc: u32, _| crc >> 1 ^ if crc & 1 != 0 { polynomial } else { 0 };
    bytes[..1 << size]
        .iter()
        .fold(start, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), step))
}
