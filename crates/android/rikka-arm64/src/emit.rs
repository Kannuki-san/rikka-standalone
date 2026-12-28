use crate::assembler::{Alu, Avx, Cc, Gpr, Map, Mem, Prefix, ShiftBy, Xmm};
use crate::context::place;
use crate::op::{
    Atomic, Binary, BitField, Extend, FloatBinary, FloatSize, FloatUnary, LoadExtend, Logic,
    MoveWide, Op, Operand, Place, Register, Rounding, Shift, ShiftKind, Unary,
};
use crate::trace::Step;
use crate::translate::{FlagsIn, MOVE_LOW, T0, T1, T2, Test, Translator};

const A: Gpr = Gpr::Rax;
const C: Gpr = Gpr::Rcx;
const D: Gpr = Gpr::Rdx;
const STATE: Gpr = Gpr::Rbp;
const THREAD: u16 = 0xde82;
const WORD: Extend = Extend {
    size: 2,
    is_signed: false,
};

const LOAD_SINGLE: Avx = Avx::new(Prefix::F3, Map::M0F, 0x10);
const STORE_SINGLE: Avx = Avx::new(Prefix::F3, Map::M0F, 0x11);
const STORE_LOW: Avx = Avx::new(Prefix::P66, Map::M0F, 0xd6);
const LOAD_ANY: Avx = Avx::new(Prefix::None, Map::M0F, 0x10);
const STORE_ANY: Avx = Avx::new(Prefix::None, Map::M0F, 0x11);
pub(crate) const FROM_GENERAL: Avx = Avx::new(Prefix::P66, Map::M0F, 0x6e);
pub(crate) const TO_GENERAL: Avx = Avx::new(Prefix::P66, Map::M0F, 0x7e);
const EXTRACT_BYTE: Avx = Avx::new(Prefix::P66, Map::M0F3A, 0x14);
const EXTRACT_PAIR: Avx = Avx::new(Prefix::P66, Map::M0F3A, 0x15);
const EXTRACT_LONG: Avx = Avx::new(Prefix::P66, Map::M0F3A, 0x16).wide();
const INSERT_LONG: Avx = Avx::new(Prefix::P66, Map::M0F3A, 0x22).wide();
const COMPARE_CODE: u8 = 0x2e;

/// Whether a constant fits an instruction of the host.
fn small(value: u64, wide: bool) -> Option<i32> {
    match wide {
        true => i32::try_from(value as i64).ok(),
        false => Some(value as u32 as i32),
    }
}

/// An instruction on the lowest number of vectors.
pub(crate) const fn scalar(size: FloatSize, code: u8) -> Avx {
    let prefix = match size {
        FloatSize::Double => Prefix::F2,
        _ => Prefix::F3,
    };
    Avx::new(prefix, Map::M0F, code)
}

/// An instruction on all numbers of vectors.
pub(crate) const fn packed(size: FloatSize, code: u8) -> Avx {
    let prefix = match size {
        FloatSize::Double => Prefix::P66,
        _ => Prefix::None,
    };
    Avx::new(prefix, Map::M0F, code)
}

pub(crate) const fn power(size: FloatSize) -> u8 {
    match size {
        FloatSize::Half => 1,
        FloatSize::Single => 2,
        FloatSize::Double => 3,
    }
}

impl Translator<'_> {
    pub(crate) fn emit(&mut self, step: &Step) {
        match step.op {
            Op::Nothing => {}
            Op::Barrier => self.asm.fence(),
            Op::Undefined
            | Op::Supervisor
            | Op::Halt(_)
            | Op::Break(_)
            | Op::InvalidateInstructions { .. } => self.stop(),
            Op::Branch { links, offset } => {
                self.branch(links, step.address.wrapping_add_signed(offset));
            }
            Op::BranchIf { condition, offset } => {
                let test = self.test(condition);
                self.go_if(test, step.address.wrapping_add_signed(offset));
            }
            Op::CompareAndBranch {
                wide,
                if_zero,
                rt,
                offset,
            } => {
                let target = step.address.wrapping_add_signed(offset);
                if rt == 31 {
                    return self.go_if(if if_zero { Test::Always } else { Test::Never }, target);
                }
                self.lose_flags();
                let value = self.read(rt);
                self.asm.test(wide, value, value);
                self.go_if(Test::If(zero(if_zero)), target);
            }
            Op::TestAndBranch {
                bit,
                if_zero,
                rt,
                offset,
            } => {
                let target = step.address.wrapping_add_signed(offset);
                if rt == 31 {
                    return self.go_if(if if_zero { Test::Always } else { Test::Never }, target);
                }
                self.lose_flags();
                let value = self.read(rt);
                self.asm.test_bit(bit > 31, value, bit);
                let cc = if if_zero { Cc::NotBelow } else { Cc::Below };
                self.go_if(Test::If(cc), target);
            }
            Op::BranchTo { rn, links, .. } => self.branch_to(rn, links),
            Op::Address {
                rd,
                is_page,
                offset,
            } if rd != 31 => {
                let from = if is_page {
                    step.address & !0xfff
                } else {
                    step.address
                };
                let to = self.write(rd);
                self.asm.mov_constant(to, from.wrapping_add_signed(offset));
            }
            Op::MoveWide { rd, .. } if rd != 31 => self.move_wide(step),
            Op::ReadSystem {
                rt,
                register: THREAD,
            } if rt != 31 => {
                let to = self.write(rt);
                self.asm.mov(true, to, Mem::at(STATE, place::THREAD));
            }
            Op::ReadSystem { .. } => self.assist(),
            Op::WriteSystem { .. } => {
                self.assist();
                self.flags = FlagsIn::Memory;
                if crate::trace::ends(&step.op) {
                    self.go_on(step.address.wrapping_add(4));
                }
            }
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
            | Op::LoadVectorLiteral { .. } => self.access(step),
            Op::LoadExclusive { rt2: None, .. }
            | Op::StoreExclusive { rt2: None, .. }
            | Op::Atomic { .. }
            | Op::CompareAndSwap { .. } => self.synchronize(step),
            Op::Vector(ref vector) => self.emit_vector(vector),
            Op::FloatConstant { .. }
            | Op::FloatUnary { .. }
            | Op::FloatConvert { .. }
            | Op::FloatBinary { .. }
            | Op::FloatFused { .. }
            | Op::FloatCompare { .. }
            | Op::FloatSelect { .. }
            | Op::FloatToInteger { .. }
            | Op::IntegerToFloat { .. }
            | Op::MoveToVector { .. }
            | Op::MoveFromVector { .. } => self.emit_float(step),
            Op::Address { .. } | Op::MoveWide { .. } => {}
            _ => self.compute(step),
        }
    }

    /// Follows a chain of moves that make one constant.
    fn move_wide(&mut self, step: &Step) {
        let Op::MoveWide {
            wide,
            kind,
            rd,
            value,
            shift,
        } = step.op
        else {
            return;
        };
        let part = u64::from(value) << shift;
        let cut = |wide: bool, value: u64| if wide { value } else { value & 0xffff_ffff };
        if kind == MoveWide::Keeping {
            self.lose_flags();
            let to = self.change(rd);
            if !wide {
                self.asm.mov(false, to, to);
            }
            self.asm.mov_constant(A, !(0xffff << shift));
            self.asm.alu(true, Alu::And, to, A);
            self.asm.mov_constant(A, part);
            self.asm.alu(true, Alu::Or, to, A);
            return;
        }
        let mut constant = cut(
            wide,
            if kind == MoveWide::Inverted {
                !part
            } else {
                part
            },
        );
        let mut count = 0;
        while let Some(next) = self.peek(count + 1)
            && !self.is_entered(count + 1)
            && let Op::MoveWide {
                wide,
                kind: MoveWide::Keeping,
                rd: same,
                value,
                shift,
            } = next.op
            && same == rd
        {
            constant = constant & !(0xffff << shift) | u64::from(value) << shift;
            constant = cut(wide, constant);
            count += 1;
        }
        self.skip(count);
        let to = self.write(rd);
        self.asm.mov_constant(to, constant);
    }

    fn compute(&mut self, step: &Step) {
        match step.op {
            Op::AddConstant {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                value,
            } => {
                let value = value as i32;
                if sets_flags && self.needs_own_flags() {
                    return self.add_flags(wide, subtracts, rd, rn, Right::Constant(value));
                }
                if sets_flags && rd == 31 {
                    return;
                }
                let from = self.read(rn);
                let to = self.write(rd);
                let value = if subtracts { -value } else { value };
                match (value, wide) {
                    (0, true) if to == from => {}
                    (0, _) => self.asm.mov(wide, to, from),
                    _ => self.asm.lea(wide, to, Mem::at(from, value)),
                }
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
                if sets_flags && self.needs_own_flags() {
                    self.lose_flags();
                    let right = self.shifted(wide, rm, shift);
                    return self.add_flags(wide, subtracts, rd, rn, right);
                }
                if rd == 31 {
                    return;
                }
                if !subtracts
                    && rn != 31
                    && rm != 31
                    && shift.kind == ShiftKind::Left
                    && shift.amount < 4
                {
                    let (base, index) = (self.read(rn), self.read(rm));
                    let to = self.write(rd);
                    let sum = Mem {
                        base,
                        index: Some((index, shift.amount)),
                        offset: 0,
                    };
                    return self.asm.lea(wide, to, sum);
                }
                self.lose_flags();
                let right = self.shifted(wide, rm, shift);
                let kind = if subtracts { Alu::Subtract } else { Alu::Add };
                self.operate(wide, kind, rd, rn, right);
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
                self.lose_flags();
                let right = self.read_or_zero(rm, A);
                self.extend(A, right, extend);
                self.asm.shift(true, ShiftBy::Left, A, shift);
                if sets_flags && self.needs_own_flags() {
                    let left = self.read(rn);
                    return self.add_flags_to(wide, subtracts, rd, left, Right::Register(A));
                }
                if sets_flags && rd == 31 {
                    return;
                }
                let left = self.read(rn);
                let kind = if subtracts { Alu::Subtract } else { Alu::Add };
                self.asm.mov(true, C, left);
                self.asm.alu(wide, kind, C, A);
                let to = self.write(rd);
                self.asm.mov(wide, to, C);
            }
            Op::AddCarry { .. } => self.add_carry(step),
            Op::LogicConstant {
                wide,
                logic,
                rd,
                rn,
                value,
            } => {
                let sets_flags = logic == Logic::AndSettingFlags;
                let is_needed = sets_flags && self.needs_own_flags();
                if sets_flags && !is_needed && rd == 31 {
                    return;
                }
                if rn == 31 && logic == Logic::Or {
                    let to = self.write(rd);
                    return self.asm.mov_constant(to, value);
                }
                self.lose_flags();
                let left = self.read_or_zero(rn, C);
                self.asm.mov(wide, A, left);
                match small(value, wide) {
                    Some(value) => self.asm.alu_constant(wide, alu(logic), A, value),
                    None => {
                        self.asm.mov_constant(C, value);
                        self.asm.alu(wide, alu(logic), A, C);
                    }
                }
                if is_needed {
                    self.flags = FlagsIn::Addition;
                }
                if !(sets_flags && rd == 31) {
                    let to = self.write(rd);
                    self.asm.mov(wide, to, A);
                }
            }
            Op::Logic { .. } => self.logic(step),
            Op::BitField { .. } => self.bit_field(step),
            Op::Extract {
                wide,
                rd,
                rn,
                rm,
                from,
            } => {
                if rd == 31 {
                    return;
                }
                self.lose_flags();
                let low = self.read_or_zero(rm, A);
                self.asm.mov(wide, A, low);
                if rn == rm {
                    self.asm.shift(wide, ShiftBy::RotateRight, A, from);
                } else if from != 0 {
                    let high = self.read_or_zero(rn, C);
                    self.asm.shift_double(wide, A, high, from);
                }
                let to = self.write(rd);
                self.asm.mov(wide, to, A);
            }
            Op::CompareIf { .. } => self.compare_if(step),
            Op::Select { .. } => self.select(step),
            Op::Unary { .. } => self.unary(step),
            Op::Binary { .. } => self.binary(step),
            Op::MultiplyAdd {
                wide,
                subtracts,
                rd,
                rn,
                rm,
                ra,
            } => {
                if rd == 31 {
                    return;
                }
                self.lose_flags();
                let left = self.read_or_zero(rn, A);
                self.asm.mov(wide, A, left);
                let right = self.read_or_zero(rm, C);
                self.asm.multiply(wide, A, right);
                self.accumulate(wide, subtracts, rd, ra);
            }
            Op::MultiplyAddLong {
                is_signed,
                subtracts,
                rd,
                rn,
                rm,
                ra,
            } => {
                if rd == 31 {
                    return;
                }
                self.lose_flags();
                let word = Extend { is_signed, ..WORD };
                let left = self.read_or_zero(rn, A);
                self.extend(A, left, word);
                let right = self.read_or_zero(rm, C);
                self.extend(C, right, word);
                self.asm.multiply(true, A, C);
                self.accumulate(true, subtracts, rd, ra);
            }
            Op::MultiplyHigh {
                is_signed,
                rd,
                rn,
                rm,
            } => {
                if rd == 31 {
                    return;
                }
                self.lose_flags();
                let left = self.read_or_zero(rn, A);
                self.asm.mov(true, A, left);
                let right = self.read_or_zero(rm, C);
                self.asm.multiply_wide(is_signed, right);
                let to = self.write(rd);
                self.asm.mov(true, to, D);
            }
            _ => self.assist(),
        }
    }

    /// Adds the product in `rax` to a register.
    fn accumulate(&mut self, wide: bool, subtracts: bool, rd: Register, ra: Register) {
        match (ra, subtracts) {
            (31, false) => {}
            (31, true) => self.asm.negate(wide, A),
            (ra, false) => {
                let sum = self.read(ra);
                self.asm.alu(wide, Alu::Add, A, sum);
            }
            (ra, true) => {
                let sum = self.read(ra);
                self.asm.mov(wide, C, sum);
                self.asm.alu(wide, Alu::Subtract, C, A);
                self.asm.mov(wide, A, C);
            }
        }
        let to = self.write(rd);
        self.asm.mov(wide, to, A);
    }

    /// The second operand of an instruction, shifted. It may be in `rax`.
    fn shifted(&mut self, wide: bool, rm: Register, shift: Shift) -> Right {
        if rm == 31 {
            return Right::Constant(0);
        }
        let from = self.read(rm);
        if shift.amount == 0 {
            return Right::Register(from);
        }
        self.asm.mov(wide, A, from);
        self.asm.shift(wide, shift_by(shift.kind), A, shift.amount);
        Right::Register(A)
    }

    fn apply(&mut self, wide: bool, kind: Alu, to: Gpr, right: Right) {
        match right {
            Right::Register(right) => self.asm.alu(wide, kind, to, right),
            Right::Constant(value) => self.asm.alu_constant(wide, kind, to, value),
        }
    }

    /// `rd = rn op right`, without flags. The last register is zero.
    fn operate(&mut self, wide: bool, kind: Alu, rd: Register, rn: Register, right: Right) {
        if rn == 31 && matches!(kind, Alu::Add | Alu::Or | Alu::Xor) {
            let to = self.write(rd);
            return match right {
                Right::Register(right) => self.asm.mov(wide, to, right),
                Right::Constant(value) if wide => self.asm.mov_constant(to, value as u64),
                Right::Constant(value) => self.asm.mov_constant(to, (value as u32).into()),
            };
        }
        let left = self.read_or_zero(rn, C);
        let is_right = right == Right::Register(self.write(rd));
        let to = self.write(rd);
        if is_right && rn != rd {
            self.asm.mov(wide, C, left);
            self.apply(wide, kind, C, right);
            return self.asm.mov(wide, to, C);
        }
        if to != left || !wide {
            self.asm.mov(wide, to, left);
        }
        self.apply(wide, kind, to, right);
    }

    fn add_flags(&mut self, wide: bool, subtracts: bool, rd: Register, rn: Register, right: Right) {
        let is_constant = matches!(self.step().op, Op::AddConstant { .. });
        self.lose_flags();
        let left = match (rn, is_constant) {
            (31, false) => self.read_or_zero(31, C),
            _ => self.read(rn),
        };
        self.add_flags_to(wide, subtracts, rd, left, right);
    }

    fn add_flags_to(&mut self, wide: bool, subtracts: bool, rd: Register, left: Gpr, right: Right) {
        self.lose_flags();
        let (kind, flags) = match subtracts {
            true => (Alu::Subtract, FlagsIn::Subtraction),
            false => (Alu::Add, FlagsIn::Addition),
        };
        if rd == 31 {
            if subtracts {
                self.apply(wide, Alu::Compare, left, right);
            } else {
                self.asm.mov(wide, C, left);
                self.apply(wide, kind, C, right);
            }
        } else {
            self.asm.mov(wide, C, left);
            self.apply(wide, kind, C, right);
            let to = self.write(rd);
            self.asm.mov(wide, to, C);
        }
        self.flags = flags;
    }

    fn add_carry(&mut self, step: &Step) {
        let Op::AddCarry {
            wide,
            subtracts,
            sets_flags,
            rd,
            rn,
            rm,
        } = step.op
        else {
            return;
        };
        self.settle_flags();
        let left = self.read_or_zero(rn, A);
        self.asm.mov(wide, A, left);
        let right = self.read_or_zero(rm, C);
        let carry = Mem::at(STATE, place::CARRY);
        if subtracts {
            self.asm.compare_byte(carry, 1);
            self.asm.alu(wide, Alu::SubtractBorrow, A, right);
        } else {
            self.asm.load(0, None, D, carry);
            self.asm.alu_constant(false, Alu::Add, D, -1);
            self.asm.alu(wide, Alu::AddCarry, A, right);
        }
        if sets_flags {
            self.flags = match subtracts {
                true => FlagsIn::Subtraction,
                false => FlagsIn::Addition,
            };
        }
        if rd != 31 {
            let to = self.write(rd);
            self.asm.mov(wide, to, A);
        }
    }

    fn logic(&mut self, step: &Step) {
        let Op::Logic {
            wide,
            logic,
            inverts,
            rd,
            rn,
            rm,
            shift,
        } = step.op
        else {
            return;
        };
        let sets_flags = logic == Logic::AndSettingFlags;
        let is_needed = sets_flags && self.needs_own_flags();
        if rd == 31 && !is_needed {
            return;
        }
        if rn == 31 && logic == Logic::Or && shift.amount == 0 {
            let from = self.read_or_zero(rm, A);
            let to = self.write(rd);
            if to != from || !wide {
                self.asm.mov(wide, to, from);
            }
            if inverts {
                self.asm.not(wide, to);
            }
            return;
        }
        self.lose_flags();
        let mut right = self.shifted(wide, rm, shift);
        if inverts {
            right = match right {
                Right::Constant(value) => Right::Constant(!value),
                Right::Register(from) => {
                    if from != A {
                        self.asm.mov(wide, A, from);
                    }
                    self.asm.not(wide, A);
                    Right::Register(A)
                }
            };
        }
        if !is_needed {
            return self.operate(wide, alu(logic), rd, rn, right);
        }
        let left = self.read_or_zero(rn, C);
        match right {
            Right::Register(right) if rd == 31 => self.asm.test(wide, left, right),
            right => {
                self.asm.mov(wide, C, left);
                self.apply(wide, Alu::And, C, right);
                if rd != 31 {
                    let to = self.write(rd);
                    self.asm.mov(wide, to, C);
                }
            }
        }
        self.flags = FlagsIn::Addition;
    }

    fn bit_field(&mut self, step: &Step) {
        let Op::BitField {
            wide,
            kind,
            rd,
            rn,
            rotation,
            last,
        } = step.op
        else {
            return;
        };
        if rd == 31 {
            return;
        }
        let width = if wide { 64 } else { 32 };
        let from = self.read_or_zero(rn, A);
        let whole = match last {
            7 => Some(0),
            15 => Some(1),
            31 if wide => Some(2),
            _ => None,
        };
        if let (0, Some(size), BitField::Unsigned | BitField::Signed) = (rotation, whole, kind) {
            let to = self.write(rd);
            let sign = (kind == BitField::Signed).then_some(wide);
            return self.asm.load(size, sign, to, from);
        }
        self.lose_flags();
        let (len, from_bit, at) = match last >= rotation {
            true => (last - rotation + 1, rotation, 0),
            false => (last + 1, 0, width - rotation),
        };
        self.asm.mov(wide, A, from);
        let right = if kind == BitField::Signed {
            ShiftBy::Arithmetic
        } else {
            ShiftBy::Right
        };
        if kind == BitField::Inserting {
            let mask = (u64::MAX >> (64 - len)) << at;
            self.asm.shift(wide, ShiftBy::Right, A, from_bit);
            self.asm.shift(wide, ShiftBy::Left, A, at);
            let to = self.change(rd);
            self.asm.mov_constant(C, mask);
            self.asm.alu(true, Alu::And, A, C);
            self.asm.not(true, C);
            self.asm.alu(wide, Alu::And, to, C);
            return self.asm.alu(wide, Alu::Or, to, A);
        }
        self.asm
            .shift(wide, ShiftBy::Left, A, width - len - from_bit);
        self.asm.shift(wide, right, A, width - len - at);
        let to = self.write(rd);
        self.asm.mov(wide, to, A);
    }

    fn compare_if(&mut self, step: &Step) {
        let Op::CompareIf {
            wide,
            subtracts,
            rn,
            with,
            condition,
            otherwise,
        } = step.op
        else {
            return;
        };
        let left = self.read_or_zero(rn, D);
        let right = match with {
            Operand::Constant(value) => Right::Constant(value.into()),
            Operand::Register(31) => Right::Constant(0),
            Operand::Register(rm) => Right::Register(self.read(rm)),
        };
        let test = self.test(condition);
        let (other, done) = (self.asm.label(), self.asm.label());
        self.jump_if(Self::inverted(test), other);
        if subtracts {
            self.apply(wide, Alu::Compare, left, right);
            self.flags = FlagsIn::Subtraction;
        } else {
            self.asm.mov(wide, A, left);
            self.apply(wide, Alu::Add, A, right);
            self.flags = FlagsIn::Addition;
        }
        self.settle_flags();
        self.asm.jump(done);
        self.asm.bind(other);
        let bit = |at: u8| i32::from(otherwise >> at & 1);
        let flags = bit(3) | bit(2) << 8 | bit(1) << 16 | bit(0) << 24;
        self.asm
            .store_constant(2, Mem::at(STATE, place::FLAGS), flags);
        self.asm.bind(done);
        self.flags = FlagsIn::Memory;
    }

    fn select(&mut self, step: &Step) {
        let Op::Select {
            wide,
            rd,
            rn,
            rm,
            condition,
            inverts,
            increments,
        } = step.op
        else {
            return;
        };
        if rd == 31 {
            return;
        }
        let yes = self.read_or_zero(rn, D);
        let no = self.read_or_zero(rm, A);
        let test = self.test(condition);
        if (rn, rm, inverts, increments) == (31, 31, false, true)
            && let Test::If(cc) = test
        {
            self.asm.set(cc.inverted(), A);
            let to = self.write(rd);
            return self.asm.load(0, None, to, A);
        }
        self.asm.mov(wide, A, no);
        if inverts {
            self.asm.not(wide, A);
        }
        if increments {
            self.asm.lea(wide, A, Mem::at(A, 1));
        }
        match test {
            Test::Always => self.asm.mov(wide, A, yes),
            Test::Never => {}
            Test::If(cc) => self.asm.move_if(wide, cc, A, yes),
            Test::IfUnordered(cc) => {
                self.asm.move_if(wide, cc, A, yes);
                self.asm.move_if(wide, Cc::Parity, A, yes);
            }
            Test::IfOrdered(cc) => {
                self.asm.mov(wide, C, A);
                self.asm.move_if(wide, cc, A, yes);
                self.asm.move_if(wide, Cc::Parity, A, C);
            }
        }
        let to = self.write(rd);
        self.asm.mov(wide, to, A);
    }

    fn unary(&mut self, step: &Step) {
        let Op::Unary { wide, kind, rd, rn } = step.op else {
            return;
        };
        if rd == 31 {
            return;
        }
        let shift = match kind {
            Unary::ReverseBytes(3) => 0,
            Unary::ReverseBytes(2) if wide => 32,
            Unary::ReverseBytes(2) => 0,
            Unary::LeadingZeros => {
                self.lose_flags();
                let from = self.read_or_zero(rn, A);
                let to = self.write(rd);
                return self.asm.leading_zeros(wide, to, from);
            }
            _ => return self.assist(),
        };
        self.lose_flags();
        let from = self.read_or_zero(rn, A);
        let to = self.write(rd);
        if to != from {
            self.asm.mov(wide, to, from);
        }
        self.asm.swap_bytes(wide, to);
        self.asm.shift(true, ShiftBy::RotateRight, to, shift);
    }

    fn binary(&mut self, step: &Step) {
        let Op::Binary {
            wide,
            kind,
            rd,
            rn,
            rm,
        } = step.op
        else {
            return;
        };
        if rd == 31 {
            return;
        }
        self.lose_flags();
        let left = self.read_or_zero(rn, A);
        let right = self.read_or_zero(rm, C);
        let shift = match kind {
            Binary::ShiftLeft => ShiftBy::Left,
            Binary::ShiftRight => ShiftBy::Right,
            Binary::ShiftArithmetic => ShiftBy::Arithmetic,
            Binary::Rotate => ShiftBy::RotateRight,
            Binary::DivideUnsigned | Binary::DivideSigned => {
                let is_signed = kind == Binary::DivideSigned;
                return self.divide(wide, is_signed, rd, left, right);
            }
        };
        self.asm.mov(wide, A, left);
        self.asm.mov(wide, C, right);
        self.asm.shift_by_rcx(wide, shift, A);
        let to = self.write(rd);
        self.asm.mov(wide, to, A);
    }

    fn divide(&mut self, wide: bool, is_signed: bool, rd: Register, left: Gpr, right: Gpr) {
        let to = self.write(rd);
        let (by_zero, by_minus_one, done) = (self.asm.label(), self.asm.label(), self.asm.label());
        self.asm.mov(wide, C, right);
        self.asm.mov(wide, A, left);
        self.asm.test(wide, C, C);
        self.asm.jump_if(Cc::Equal, by_zero);
        if is_signed {
            self.asm.alu_constant(wide, Alu::Compare, C, -1);
            self.asm.jump_if(Cc::Equal, by_minus_one);
            self.asm.spread_sign(wide);
        } else {
            self.asm.mov_constant(D, 0);
        }
        self.asm.divide(wide, is_signed, C);
        self.asm.jump(done);
        if is_signed {
            self.asm.bind(by_minus_one);
            self.asm.negate(wide, A);
            self.asm.jump(done);
        }
        self.asm.bind(by_zero);
        self.asm.mov_constant(A, 0);
        self.asm.bind(done);
        self.asm.mov(wide, to, A);
    }

    // Memory.

    fn load_general(&mut self, size: u8, extend: LoadExtend, rt: Register, from: Mem) {
        let to = self.write_or_drop(rt, A);
        let sign = match extend {
            LoadExtend::Zero => None,
            LoadExtend::SignToWord => Some(false),
            LoadExtend::SignToWhole => Some(true),
        };
        self.asm.load(size, sign, to, from);
    }

    fn store_general(&mut self, size: u8, rt: Register, to: Mem) {
        match rt {
            31 => self.asm.store_constant(size, to, 0),
            rt => {
                let from = self.read(rt);
                self.asm.store(size, to, from);
            }
        }
    }

    pub(crate) fn load_vector(&mut self, size: u8, rt: Register, from: Mem) {
        let to = self.write_clean(rt, size);
        match size {
            0 | 1 => {
                self.asm.load(size, None, A, from);
                self.asm.avx(FROM_GENERAL, to.0, 0, A);
            }
            2 => self.asm.avx(LOAD_SINGLE, to.0, 0, from),
            3 => self.asm.avx(MOVE_LOW, to.0, 0, from),
            _ => self.asm.avx(LOAD_ANY, to.0, 0, from),
        }
    }

    pub(crate) fn store_vector(&mut self, size: u8, rt: Register, to: Mem) {
        let from = self.read_vector(rt, size);
        match size {
            0 => self.asm.avx_constant(EXTRACT_BYTE, from.0, 0, to, 0),
            1 => self.asm.avx_constant(EXTRACT_PAIR, from.0, 0, to, 0),
            2 => self.asm.avx(STORE_SINGLE, from.0, 0, to),
            3 => self.asm.avx(STORE_LOW, from.0, 0, to),
            _ => self.asm.avx(STORE_ANY, from.0, 0, to),
        }
    }

    fn literal(&mut self, step: &Step, offset: i64) -> Mem {
        self.asm
            .mov_constant(A, step.address.wrapping_add_signed(offset));
        Mem::at(A, 0)
    }

    /// The place behind another one, for the second of a pair.
    const fn behind(place: Mem, size: u8) -> Mem {
        Mem {
            offset: place.offset + (1 << size),
            ..place
        }
    }

    fn access(&mut self, step: &Step) {
        match step.op {
            Op::Load {
                size,
                extend,
                rt,
                place,
            } => {
                let (from, after) = self.locate(place);
                self.load_general(size, extend, rt, from);
                self.finish_place(after);
            }
            Op::Store { size, rt, place } => {
                if self.is_base_stored(place, rt) {
                    return self.assist();
                }
                let (to, after) = self.locate(place);
                self.store_general(size, rt, to);
                self.finish_place(after);
            }
            Op::StoreRelease { size, rt, place } => {
                let (to, _) = self.locate(place);
                let value = self.read_or_zero(rt, C);
                self.asm.mov(true, C, value);
                self.asm.exchange(size, to, C);
            }
            Op::LoadPair {
                size,
                is_signed,
                rt,
                rt2,
                place,
            } => {
                let extend = match is_signed {
                    true => LoadExtend::SignToWhole,
                    false => LoadExtend::Zero,
                };
                let (from, after) = self.locate(place);
                let second = Self::behind(from, size);
                if matches!(place, Place::Offset { rn, .. } if rn == rt) {
                    self.load_general(size, extend, rt2, second);
                    self.load_general(size, extend, rt, from);
                } else {
                    self.load_general(size, extend, rt, from);
                    self.load_general(size, extend, rt2, second);
                }
                self.finish_place(after);
            }
            Op::StorePair {
                size,
                rt,
                rt2,
                place,
            } => {
                if self.is_base_stored(place, rt) || self.is_base_stored(place, rt2) {
                    return self.assist();
                }
                let (to, after) = self.locate(place);
                self.store_general(size, rt, to);
                self.store_general(size, rt2, Self::behind(to, size));
                self.finish_place(after);
            }
            Op::LoadLiteral {
                size,
                is_signed,
                rt,
                offset,
            } => {
                let from = self.literal(step, offset);
                let extend = match is_signed {
                    true => LoadExtend::SignToWhole,
                    false => LoadExtend::Zero,
                };
                self.load_general(size, extend, rt, from);
            }
            Op::LoadVectorLiteral { size, rt, offset } => {
                let from = self.literal(step, offset);
                self.load_vector(size, rt, from);
            }
            Op::LoadVector { size, rt, place } => {
                let (from, after) = self.locate(place);
                self.load_vector(size, rt, from);
                self.finish_place(after);
            }
            Op::StoreVector { size, rt, place } => {
                let (to, after) = self.locate(place);
                self.store_vector(size, rt, to);
                self.finish_place(after);
            }
            Op::LoadVectorPair {
                size,
                rt,
                rt2,
                place,
            } => {
                let (from, after) = self.locate(place);
                self.load_vector(size, rt, from);
                self.load_vector(size, rt2, Self::behind(from, size));
                self.finish_place(after);
            }
            Op::StoreVectorPair {
                size,
                rt,
                rt2,
                place,
            } => {
                let (to, after) = self.locate(place);
                self.store_vector(size, rt, to);
                self.store_vector(size, rt2, Self::behind(to, size));
                self.finish_place(after);
            }
            _ => self.assist(),
        }
    }

    /// Whether a store writes the base it also moves, as it was before.
    const fn is_base_stored(&self, place: Place, rt: Register) -> bool {
        match place {
            Place::Before { rn, .. } => rn == rt,
            _ => false,
        }
    }

    fn synchronize(&mut self, step: &Step) {
        match step.op {
            Op::LoadExclusive { size, rt, rn, .. } => {
                let base = self.read(rn);
                self.asm.store(3, Mem::at(STATE, place::SEEN_ADDRESS), base);
                self.asm.load(size, None, A, Mem::at(base, 0));
                self.asm.store(3, Mem::at(STATE, place::SEEN), A);
                if rt != 31 {
                    let to = self.write(rt);
                    self.asm.mov(true, to, A);
                }
            }
            Op::StoreExclusive {
                size, rs, rt, rn, ..
            } => {
                self.lose_flags();
                let base = self.read(rn);
                let value = self.read_or_zero(rt, C);
                let done = self.asm.label();
                self.asm.mov_constant(D, 1);
                let seen = Mem::at(STATE, place::SEEN_ADDRESS);
                self.asm.alu(true, Alu::Compare, base, seen);
                self.asm.store_constant(3, seen, -1);
                self.asm.jump_if(Cc::NotEqual, done);
                self.asm.mov(true, A, Mem::at(STATE, place::SEEN));
                self.asm.compare_exchange(size, Mem::at(base, 0), value);
                self.asm.set(Cc::NotEqual, D);
                self.asm.bind(done);
                if rs != 31 {
                    let to = self.write(rs);
                    self.asm.mov(false, to, D);
                }
            }
            Op::Atomic {
                size,
                kind: kind @ (Atomic::Add | Atomic::Swap),
                rs,
                rt,
                rn,
            } => {
                self.lose_flags();
                let base = Mem::at(self.read(rn), 0);
                let value = self.read_or_zero(rs, A);
                self.asm.mov(true, A, value);
                match kind {
                    Atomic::Add => self.asm.exchange_add(size, base, A),
                    _ => self.asm.exchange(size, base, A),
                }
                if rt != 31 {
                    let to = self.write(rt);
                    self.asm.load(size, None, to, A);
                }
            }
            Op::CompareAndSwap { size, rs, rt, rn } => {
                self.lose_flags();
                let base = Mem::at(self.read(rn), 0);
                let value = self.read_or_zero(rt, C);
                let expected = self.read_or_zero(rs, A);
                self.asm.mov(true, A, expected);
                self.asm.compare_exchange(size, base, value);
                if rs != 31 {
                    let to = self.write(rs);
                    self.asm.load(size, None, to, A);
                }
            }
            _ => self.assist(),
        }
    }

    // Numbers with a point.

    fn emit_float(&mut self, step: &Step) {
        let is_half = match step.op {
            Op::FloatUnary { size, .. }
            | Op::FloatBinary { size, .. }
            | Op::FloatFused { size, .. }
            | Op::FloatCompare { size, .. }
            | Op::FloatToInteger { size, .. }
            | Op::IntegerToFloat { size, .. } => size == FloatSize::Half,
            Op::FloatConvert { from, to, .. } => from == FloatSize::Half || to == FloatSize::Half,
            _ => false,
        };
        if is_half {
            return self.assist();
        }
        match step.op {
            Op::FloatConstant { size, rd, bits } => {
                self.asm.mov_constant(A, bits);
                let to = self.write_clean(rd, power(size));
                self.asm.avx(FROM_GENERAL.wide(), to.0, 0, A);
            }
            Op::FloatUnary { size, kind, rd, rn } => self.float_unary(size, kind, rd, rn),
            Op::FloatConvert { from, to, rd, rn } => {
                let value = self.read_vector(rn, power(from));
                let result = self.write_low(rd, power(to));
                self.asm.avx(scalar(from, 0x5a), result.0, value.0, value);
            }
            Op::FloatBinary {
                size,
                kind,
                rd,
                rn,
                rm,
            } => self.float_binary(size, kind, rd, rn, rm),
            Op::FloatFused {
                size,
                negates_product,
                negates_sum,
                rd,
                rn,
                rm,
                ra,
            } => {
                let code = match (negates_product, negates_sum) {
                    (false, false) => 0xb9,
                    (false, true) => 0xbb,
                    (true, false) => 0xbd,
                    (true, true) => 0xbf,
                };
                let low = power(size);
                let (left, right) = (self.read_vector(rn, low), self.read_vector(rm, low));
                let sum = self.read_vector(ra, low);
                self.move_vector(T0, sum);
                self.asm.avx(fused(size, code), T0.0, left.0, right);
                let to = self.write_low(rd, low);
                self.move_vector(to, T0);
            }
            Op::FloatCompare { size, rn, rm } => {
                self.lose_flags();
                if !self.needs_own_flags() {
                    return;
                }
                let left = self.read_vector(rn, power(size));
                let right = match rm {
                    Some(rm) => self.read_vector(rm, power(size)),
                    None => {
                        self.zero_vector(T0);
                        T0
                    }
                };
                self.asm.avx(packed(size, COMPARE_CODE), left.0, 0, right);
                self.flags = FlagsIn::Comparison;
            }
            Op::FloatSelect {
                size,
                rd,
                rn,
                rm,
                condition,
            } => {
                let low = power(size);
                let (yes, no) = (self.read_vector(rn, low), self.read_vector(rm, low));
                let test = self.test(condition);
                let done = self.asm.label();
                self.move_vector(T0, yes);
                self.jump_if(test, done);
                self.move_vector(T0, no);
                self.asm.bind(done);
                let to = self.write_low(rd, low);
                self.move_vector(to, T0);
            }
            Op::FloatToInteger { .. } => self.float_to_integer(step),
            Op::IntegerToFloat { .. } => self.integer_to_float(step),
            Op::MoveToVector { size, high, rd, rn } => {
                let from = self.read_or_zero(rn, A);
                if high {
                    let old = self.read_vector(rd, 4);
                    let to = self.write_vector(rd);
                    return self.asm.avx_constant(INSERT_LONG, to.0, old.0, from, 1);
                }
                if size == 1 {
                    self.asm.load(1, None, A, from);
                    let to = self.write_clean(rd, 1);
                    return self.asm.avx(FROM_GENERAL, to.0, 0, A);
                }
                let to = self.write_clean(rd, size);
                let op = if size == 3 {
                    FROM_GENERAL.wide()
                } else {
                    FROM_GENERAL
                };
                self.asm.avx(op, to.0, 0, from);
            }
            Op::MoveFromVector { size, high, rd, rn } => {
                if rd == 31 {
                    return;
                }
                let from = self.read_vector(rn, if high { 4 } else { size });
                let to = self.write(rd);
                match (size, high) {
                    (_, true) => self.asm.avx_constant(EXTRACT_LONG, from.0, 0, to, 1),
                    (1, _) => {
                        self.asm.avx(TO_GENERAL, from.0, 0, to);
                        self.asm.load(1, None, to, to);
                    }
                    (2, _) => self.asm.avx(TO_GENERAL, from.0, 0, to),
                    _ => self.asm.avx(TO_GENERAL.wide(), from.0, 0, to),
                }
            }
            _ => self.assist(),
        }
    }

    pub(crate) fn zero_vector(&mut self, to: Xmm) {
        const XOR: Avx = Avx::new(Prefix::P66, Map::M0F, 0xef);
        self.asm.avx(XOR, to.0, to.0, to);
    }

    fn float_unary(&mut self, size: FloatSize, kind: FloatUnary, rd: Register, rn: Register) {
        let low = power(size);
        let from = self.read_vector(rn, low);
        match kind {
            FloatUnary::Move => {
                let to = self.write_low(rd, low);
                self.move_vector(to, from);
            }
            FloatUnary::Absolute | FloatUnary::Negate => {
                self.sign_mask(T0, size);
                let to = self.write_low(rd, low);
                let code = if kind == FloatUnary::Negate {
                    0x57
                } else {
                    0x55
                };
                self.asm.avx(packed(size, code), to.0, T0.0, from);
            }
            FloatUnary::SquareRoot => {
                let to = self.write_low(rd, low);
                self.asm.avx(scalar(size, 0x51), to.0, from.0, from);
            }
            FloatUnary::Round(rounding) => {
                let Some(mode) = round_mode(rounding) else {
                    return self.assist();
                };
                let code = if size == FloatSize::Double {
                    0x0b
                } else {
                    0x0a
                };
                let op = Avx::new(Prefix::P66, Map::M0F3A, code);
                let to = self.write_low(rd, low);
                self.asm.avx_constant(op, to.0, from.0, from, mode);
            }
        }
    }

    /// Only the signs of all numbers.
    pub(crate) fn sign_mask(&mut self, to: Xmm, size: FloatSize) {
        const EQUAL: Avx = Avx::new(Prefix::P66, Map::M0F, 0x76);
        const SHIFT_LEFT: u8 = 6;
        self.asm.avx(EQUAL, to.0, to.0, to);
        let (code, by) = match size {
            FloatSize::Double => (0x73, 63),
            _ => (0x72, 31),
        };
        let op = Avx::new(Prefix::P66, Map::M0F, code);
        self.asm.avx_constant(op, SHIFT_LEFT, to.0, to, by);
    }

    fn float_binary(
        &mut self,
        size: FloatSize,
        kind: FloatBinary,
        rd: Register,
        rn: Register,
        rm: Register,
    ) {
        let low = power(size);
        let (left, right) = (self.read_vector(rn, low), self.read_vector(rm, low));
        let code = match kind {
            FloatBinary::Multiply | FloatBinary::NegateMultiply => 0x59,
            FloatBinary::Divide => 0x5e,
            FloatBinary::Add => 0x58,
            FloatBinary::Subtract => 0x5c,
            FloatBinary::Max | FloatBinary::Min => {
                self.float_limit(size, kind == FloatBinary::Max, left, right);
                self.float_unless_nan(size, left, right);
                let to = self.write_low(rd, low);
                return self.move_vector(to, T0);
            }
            FloatBinary::MaxNumber | FloatBinary::MinNumber => {
                self.lose_flags();
                self.float_limit(size, kind == FloatBinary::MaxNumber, left, right);
                let done = self.asm.label();
                let to = self.write_low(rd, low);
                self.asm.avx(packed(size, COMPARE_CODE), left.0, 0, right);
                self.assist_if(Test::If(Cc::Parity), done);
                self.move_vector(to, T0);
                return self.asm.bind(done);
            }
        };
        let to = self.write_low(rd, low);
        self.asm.avx(scalar(size, code), to.0, left.0, right);
        if kind == FloatBinary::NegateMultiply {
            self.sign_mask(T0, size);
            self.asm.avx(packed(size, 0x57), to.0, to.0, T0);
        }
    }

    /// Finds the larger or smaller numbers, where zeros have signs. The result
    /// is in `T0`.
    pub(crate) fn float_limit(&mut self, size: FloatSize, is_max: bool, left: Xmm, right: Xmm) {
        const AND: u8 = 0x54;
        const OR: u8 = 0x56;
        let (code, join) = if is_max { (0x5f, AND) } else { (0x5d, OR) };
        self.asm.avx(packed(size, code), T0.0, left.0, right);
        self.asm.avx(packed(size, code), T1.0, right.0, left);
        self.asm.avx(packed(size, join), T0.0, T0.0, T1);
    }

    /// Sets in `T1` what lanes of two operands cannot be compared.
    pub(crate) fn float_unordered(&mut self, size: FloatSize, left: Xmm, right: Xmm) {
        const COMPARE: u8 = 0xc2;
        const UNORDERED: u8 = 3;
        self.asm
            .avx_constant(packed(size, COMPARE), T1.0, left.0, right, UNORDERED);
    }

    /// Makes those lanes of `T0` no numbers for which an operand is none.
    pub(crate) fn float_unless_nan(&mut self, size: FloatSize, left: Xmm, right: Xmm) {
        const ADD: u8 = 0x58;
        let code = if size == FloatSize::Double {
            0x4b
        } else {
            0x4a
        };
        let blend = Avx::new(Prefix::P66, Map::M0F3A, code);
        self.float_unordered(size, left, right);
        self.asm.avx(packed(size, ADD), T2.0, left.0, right);
        self.asm.avx_constant(blend, T0.0, T0.0, T2, T1.0 << 4);
    }

    fn float_to_integer(&mut self, step: &Step) {
        let Op::FloatToInteger {
            size,
            wide,
            is_signed,
            rounding,
            fraction: 0,
            rd,
            rn,
        } = step.op
        else {
            return self.assist();
        };
        if rd == 31 {
            return;
        }
        let from = self.read_vector(rn, power(size));
        let mut value = from;
        if rounding != Rounding::TowardZero {
            let Some(mode) = round_mode(rounding) else {
                return self.assist();
            };
            let code = if size == FloatSize::Double {
                0x0b
            } else {
                0x0a
            };
            let op = Avx::new(Prefix::P66, Map::M0F3A, code);
            self.asm.avx_constant(op, T0.0, from.0, from, mode);
            value = T0;
        }
        self.lose_flags();
        let to = self.write(rd);
        let done = self.asm.label();
        self.asm.avx(scalar(size, 0x2c).wide(), A as u8, 0, value);
        match (wide, is_signed) {
            (true, true) => {
                self.asm.alu_constant(true, Alu::Compare, A, 1);
                self.assist_if(Test::If(Cc::Overflow), done);
            }
            (true, false) => {
                self.asm.test(true, A, A);
                self.assist_if(Test::If(Cc::Sign), done);
            }
            (false, true) => {
                self.asm.load(2, Some(true), C, A);
                self.asm.alu(true, Alu::Compare, C, A);
                self.assist_if(Test::If(Cc::NotEqual), done);
            }
            (false, false) => {
                self.asm.mov(false, C, A);
                self.asm.alu(true, Alu::Compare, C, A);
                self.assist_if(Test::If(Cc::NotEqual), done);
            }
        }
        self.asm.mov(wide, to, A);
        self.asm.bind(done);
    }

    fn integer_to_float(&mut self, step: &Step) {
        let Op::IntegerToFloat {
            size,
            wide,
            is_signed,
            fraction: 0,
            rd,
            rn,
        } = step.op
        else {
            return self.assist();
        };
        let from = self.read_or_zero(rn, A);
        let op = scalar(size, 0x2a);
        let done = self.asm.label();
        let (op, from) = match (wide, is_signed) {
            (true, true) => (op.wide(), from),
            (false, true) => (op, from),
            (false, false) => {
                self.asm.mov(false, A, from);
                (op.wide(), A)
            }
            (true, false) => {
                self.lose_flags();
                let _ = self.write_low(rd, power(size));
                self.asm.test(true, from, from);
                self.assist_if(Test::If(Cc::Sign), done);
                (op.wide(), from)
            }
        };
        self.zero_vector(T0);
        let to = self.write_low(rd, power(size));
        self.asm.avx(op, to.0, T0.0, from);
        self.asm.bind(done);
    }
}

/// The right operand of an instruction of whole numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Right {
    Register(Gpr),
    Constant(i32),
}

const fn zero(is_zero: bool) -> Cc {
    if is_zero { Cc::Equal } else { Cc::NotEqual }
}

const fn alu(logic: Logic) -> Alu {
    match logic {
        Logic::And | Logic::AndSettingFlags => Alu::And,
        Logic::Or => Alu::Or,
        Logic::Xor => Alu::Xor,
    }
}

const fn shift_by(kind: ShiftKind) -> ShiftBy {
    match kind {
        ShiftKind::Left => ShiftBy::Left,
        ShiftKind::Right => ShiftBy::Right,
        ShiftKind::Arithmetic => ShiftBy::Arithmetic,
        ShiftKind::Rotate => ShiftBy::RotateRight,
    }
}

/// How instructions of the host round, without telling that they did.
pub(crate) const fn round_mode(rounding: Rounding) -> Option<u8> {
    const QUIETLY: u8 = 8;
    match rounding {
        Rounding::Nearest => Some(QUIETLY),
        Rounding::Down => Some(QUIETLY | 1),
        Rounding::Up => Some(QUIETLY | 2),
        Rounding::TowardZero => Some(QUIETLY | 3),
        Rounding::Current => Some(QUIETLY | 4),
        Rounding::Away => None,
    }
}

/// An instruction that multiplies and adds with one rounding.
pub(crate) const fn fused(size: FloatSize, code: u8) -> Avx {
    let op = Avx::new(Prefix::P66, Map::M0F38, code);
    match size {
        FloatSize::Double => op.wide(),
        _ => op,
    }
}
