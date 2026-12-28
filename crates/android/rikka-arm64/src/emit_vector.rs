use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::assembler::{Avx, Cc, Gpr, Map, Mem, Prefix, Xmm};
use crate::emit::{FROM_GENERAL, fused, packed, power, round_mode, scalar};
use crate::op::{ByLane, FloatSize, Rounding, Vector, VectorKind as K, Width};
use crate::translate::{MOVE_LOW, T0, T1, T2, Test, Translator};
use crate::vector::replicate;

const A: Gpr = Gpr::Rax;

const fn op(code: u8) -> Avx {
    Avx::new(Prefix::P66, Map::M0F, code)
}

const fn op38(code: u8) -> Avx {
    Avx::new(Prefix::P66, Map::M0F38, code)
}

const fn op3a(code: u8) -> Avx {
    Avx::new(Prefix::P66, Map::M0F3A, code)
}

const AND: Avx = op(0xdb);
const AND_NOT: Avx = op(0xdf);
const OR: Avx = op(0xeb);
const XOR: Avx = op(0xef);
const EQUAL: [Avx; 4] = [op(0x74), op(0x75), op(0x76), op38(0x29)];
const GREATER: [Avx; 4] = [op(0x64), op(0x65), op(0x66), op38(0x37)];
const ADD: [Avx; 4] = [op(0xfc), op(0xfd), op(0xfe), op(0xd4)];
const SUBTRACT: [Avx; 4] = [op(0xf8), op(0xf9), op(0xfa), op(0xfb)];
const MAX_SIGNED: [Avx; 3] = [op38(0x3c), op(0xee), op38(0x3d)];
const MIN_SIGNED: [Avx; 3] = [op38(0x38), op(0xea), op38(0x39)];
const MAX_UNSIGNED: [Avx; 3] = [op(0xde), op38(0x3e), op38(0x3f)];
const MIN_UNSIGNED: [Avx; 3] = [op(0xda), op38(0x3a), op38(0x3b)];
const ZIP_LOW: [Avx; 4] = [op(0x60), op(0x61), op(0x62), op(0x6c)];
const ZIP_HIGH: [Avx; 4] = [op(0x68), op(0x69), op(0x6a), op(0x6d)];
const WIDEN_SIGNED: [Avx; 3] = [op38(0x20), op38(0x23), op38(0x25)];
const WIDEN_UNSIGNED: [Avx; 3] = [op38(0x30), op38(0x33), op38(0x35)];
const SPREAD: [Avx; 4] = [op38(0x78), op38(0x79), op38(0x58), op38(0x59)];
const SHUFFLE_BYTES: Avx = op38(0x00);
const SHIFT_BYTES: Avx = op(0x73);
const ALIGN: Avx = op3a(0x0f);
const SHUFFLE_WORDS: Avx = Avx::new(Prefix::None, Map::M0F, 0xc6);
const PERMUTE_WORDS: Avx = op(0x70);
const MULTIPLY_PAIRS: Avx = op(0xd5);
const MULTIPLY_WORDS: Avx = op38(0x40);
const MULTIPLY_LONG_SIGNED: Avx = op38(0x28);
const MULTIPLY_LONG_UNSIGNED: Avx = op(0xf4);
const TEST: Avx = op38(0x17);

/// Which number of an instruction shifts how.
const SHIFT_RIGHT: u8 = 2;
const SHIFT_ARITHMETIC: u8 = 4;
const SHIFT_LEFT: u8 = 6;
const BYTES_RIGHT: u8 = 3;

/// The address of a constant, which stays forever.
fn constant(value: u128) -> u64 {
    #[repr(align(16))]
    struct Aligned(#[allow(dead_code)] u128);
    static KNOWN: OnceLock<Mutex<HashMap<u128, u64>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Mutex::default);
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    *known
        .entry(value)
        .or_insert_with(|| std::ptr::from_ref(Box::leak(Box::new(Aligned(value)))) as u64)
}

/// Picks bytes by their numbers, where those that are too large give zero.
fn picks(byte: impl Fn(usize) -> usize) -> u128 {
    const NOTHING: usize = 0x80;
    (0..16).fold(0, |all, at| {
        all | (byte(at).min(NOTHING) as u128) << (at * 8)
    })
}

/// How much of the operands an instruction reads and writes.
const fn low(vector: &Vector) -> u8 {
    match vector.width {
        Width::Scalar => vector.size,
        Width::Half => 3,
        Width::Full => 4,
    }
}

impl Translator<'_> {
    /// Loads a constant, with zeros or ones made in place.
    fn load_constant(&mut self, to: Xmm, value: u128) {
        const LOAD: Avx = op(0x6f);
        match value {
            0 => self.zero_vector(to),
            u128::MAX => self.asm.avx(EQUAL[2], to.0, to.0, to),
            value => {
                self.asm.mov_constant(A, constant(value));
                self.asm.avx(LOAD, to.0, 0, Mem::at(A, 0));
            }
        }
    }

    fn operands(&mut self, vector: &Vector) -> (Xmm, Xmm) {
        let low = low(vector);
        (
            self.read_vector(vector.rn, low),
            self.read_vector(vector.rm, low),
        )
    }

    fn result(&mut self, vector: &Vector) -> Xmm {
        self.write_low(vector.rd, low(vector))
    }

    /// `rd = rn op rm` with one instruction of the host.
    fn simply(&mut self, vector: &Vector, op: Avx) {
        let (n, m) = self.operands(vector);
        let to = self.result(vector);
        self.asm.avx(op, to.0, n.0, m);
    }

    /// Moves what an instruction has made in `T0` to where it belongs.
    fn keep(&mut self, vector: &Vector) {
        let to = self.result(vector);
        self.move_vector(to, T0);
    }

    pub(crate) fn emit_vector(&mut self, vector: &Vector) {
        let size = usize::from(vector.size);
        let is_scalar = vector.width == Width::Scalar;
        match vector.kind {
            K::And => self.simply(vector, AND),
            K::Or if vector.rn == vector.rm => {
                let from = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                self.move_vector(to, from);
            }
            K::Or => self.simply(vector, OR),
            K::Xor => self.simply(vector, XOR),
            K::AndNot => {
                let (n, m) = self.operands(vector);
                let to = self.result(vector);
                self.asm.avx(AND_NOT, to.0, m.0, n);
            }
            K::OrNot => {
                let (n, m) = self.operands(vector);
                self.load_constant(T0, u128::MAX);
                self.asm.avx(XOR, T0.0, T0.0, m);
                let to = self.result(vector);
                self.asm.avx(OR, to.0, n.0, T0);
            }
            K::Not => {
                let n = self.read_vector(vector.rn, low(vector));
                self.load_constant(T0, u128::MAX);
                let to = self.result(vector);
                self.asm.avx(XOR, to.0, T0.0, n);
            }
            K::SelectByResult | K::InsertIfTrue | K::InsertIfFalse => self.select_bits(vector),
            K::Add => self.simply(vector, ADD[size]),
            K::Subtract => self.simply(vector, SUBTRACT[size]),
            K::Multiply if size == 1 => self.simply(vector, MULTIPLY_PAIRS),
            K::Multiply if size == 2 => self.simply(vector, MULTIPLY_WORDS),
            K::MultiplyAdd | K::MultiplySubtract if size != 0 => {
                let (n, m) = self.operands(vector);
                self.multiply_accumulate(vector, n, m);
            }
            K::Equal => self.simply(vector, EQUAL[size]),
            K::Greater { signed: true } => self.simply(vector, GREATER[size]),
            K::GreaterOrEqual { signed: true } => {
                let (n, m) = self.operands(vector);
                self.asm.avx(GREATER[size], T0.0, m.0, n);
                self.invert_into(vector);
            }
            K::Greater { signed: false } | K::GreaterOrEqual { signed: false } if size < 3 => {
                let (n, m) = self.operands(vector);
                let is_strict = matches!(vector.kind, K::Greater { .. });
                let limit = if is_strict {
                    MIN_UNSIGNED
                } else {
                    MAX_UNSIGNED
                };
                self.asm.avx(limit[size], T0.0, n.0, m);
                self.asm.avx(EQUAL[size], T0.0, T0.0, n);
                match is_strict {
                    true => self.invert_into(vector),
                    false => self.keep(vector),
                }
            }
            K::Test => {
                let (n, m) = self.operands(vector);
                self.asm.avx(AND, T0.0, n.0, m);
                self.zero_vector(T1);
                self.asm.avx(EQUAL[size], T0.0, T0.0, T1);
                self.invert_into(vector);
            }
            K::Max { signed } if size < 3 => {
                let op = if signed { MAX_SIGNED } else { MAX_UNSIGNED };
                self.simply(vector, op[size]);
            }
            K::Min { signed } if size < 3 => {
                let op = if signed { MIN_SIGNED } else { MIN_UNSIGNED };
                self.simply(vector, op[size]);
            }
            K::Difference {
                signed,
                accumulates,
            } if size < 3 => {
                let (n, m) = self.operands(vector);
                let (max, min) = match signed {
                    true => (MAX_SIGNED, MIN_SIGNED),
                    false => (MAX_UNSIGNED, MIN_UNSIGNED),
                };
                self.asm.avx(max[size], T0.0, n.0, m);
                self.asm.avx(min[size], T1.0, n.0, m);
                self.asm.avx(SUBTRACT[size], T0.0, T0.0, T1);
                self.accumulate_or_keep(vector, accumulates);
            }
            K::AddHalving {
                signed: false,
                rounds: true,
            } if size < 2 => self.simply(vector, op(if size == 0 { 0xe0 } else { 0xe3 })),
            K::AddPairs if !is_scalar && vector.width == Width::Full && matches!(size, 1 | 2) => {
                self.simply(vector, op38(size as u8));
            }
            K::Absolute { saturates: false } if size < 3 => {
                let n = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                self.asm.avx(op38(0x1c + size as u8), to.0, 0, n);
            }
            K::Negate { saturates: false } => {
                let n = self.read_vector(vector.rn, low(vector));
                self.zero_vector(T0);
                let to = self.result(vector);
                self.asm.avx(SUBTRACT[size], to.0, T0.0, n);
            }
            K::GreaterThanZero | K::LessThanZero | K::EqualZero => {
                let n = self.read_vector(vector.rn, low(vector));
                self.zero_vector(T0);
                let to = self.result(vector);
                match vector.kind {
                    K::EqualZero => self.asm.avx(EQUAL[size], to.0, n.0, T0),
                    K::GreaterThanZero => self.asm.avx(GREATER[size], to.0, n.0, T0),
                    _ => self.asm.avx(GREATER[size], to.0, T0.0, n),
                }
            }
            K::GreaterOrEqualZero | K::LessOrEqualZero => {
                let n = self.read_vector(vector.rn, low(vector));
                self.zero_vector(T0);
                match vector.kind {
                    K::GreaterOrEqualZero => self.asm.avx(GREATER[size], T0.0, T0.0, n),
                    _ => self.asm.avx(GREATER[size], T0.0, n.0, T0),
                }
                self.invert_into(vector);
            }
            K::Reverse(group) => {
                let turned = (1 << (group - vector.size)) - 1;
                let mask = picks(|at| ((at >> size) ^ turned) << size | at & ((1 << size) - 1));
                self.shuffle(vector, mask);
            }
            K::Constant | K::ConstantOr | K::ConstantAndNot => self.constants(vector),
            K::ShiftLeft
            | K::ShiftRight { rounds: false, .. }
            | K::ShiftLeftLong { .. }
            | K::ShiftLeftLongBySize => self.shift(vector),
            K::ShiftRightNarrow { rounds: false } | K::Narrow => self.narrow(vector),
            K::AddLong { signed }
            | K::SubtractLong { signed }
            | K::MultiplyLong { signed }
            | K::MultiplyAddLong { signed }
            | K::MultiplySubtractLong { signed } => {
                let (n, m) = (
                    self.read_vector(vector.rn, 4),
                    self.read_vector(vector.rm, 4),
                );
                self.long(vector, vector.kind, signed, n, m);
            }
            K::AddWide { signed } | K::SubtractWide { signed } => {
                let (n, m) = (
                    self.read_vector(vector.rn, 4),
                    self.read_vector(vector.rm, 4),
                );
                self.widen(T1, m, vector, signed);
                let table = match vector.kind {
                    K::AddWide { .. } => ADD,
                    _ => SUBTRACT,
                };
                let to = self.write_vector(vector.rd);
                self.asm.avx(table[size + 1], to.0, n.0, T1);
            }
            K::ByLane(kind) => self.by_lane(vector, kind),
            K::Lookup { keeps: false } if vector.number == 1 => {
                let table = self.read_vector(vector.rn, 4);
                let index = self.read_vector(vector.rm, low(vector));
                self.load_constant(T0, 0x7070_7070_7070_7070_7070_7070_7070_7070);
                self.asm.avx(op(0xdc), T0.0, T0.0, index);
                let to = self.result(vector);
                self.asm.avx(SHUFFLE_BYTES, to.0, table.0, T0);
            }
            K::CopyLane
            | K::CopyGeneral
            | K::InsertGeneral
            | K::InsertLane
            | K::MoveToGeneral { .. } => self.copy(vector),
            K::ZipLow
            | K::ZipHigh
            | K::UnzipEven
            | K::UnzipOdd
            | K::TransposeEven
            | K::TransposeOdd
            | K::ExtractBytes => self.permute(vector),
            K::AesEncrypt | K::AesDecrypt | K::AesMixColumns | K::AesInverseMixColumns => {
                self.cipher(vector);
            }
            K::MultiplyPolynomialLong if size == 3 => {
                let (n, m) = (
                    self.read_vector(vector.rn, 4),
                    self.read_vector(vector.rm, 4),
                );
                let halves = if vector.width == Width::Full { 0x11 } else { 0 };
                let to = self.write_vector(vector.rd);
                self.asm.avx_constant(op3a(0x44), to.0, n.0, m, halves);
            }
            _ => self.emit_float_vector(vector),
        }
    }

    /// Moves the opposite of `T0` to where the result belongs.
    fn invert_into(&mut self, vector: &Vector) {
        self.load_constant(T1, u128::MAX);
        let to = self.result(vector);
        self.asm.avx(XOR, to.0, T0.0, T1);
    }

    fn accumulate_or_keep(&mut self, vector: &Vector, accumulates: bool) {
        if !accumulates {
            return self.keep(vector);
        }
        let sum = self.read_vector(vector.rd, low(vector));
        let to = self.result(vector);
        self.asm.avx(ADD[usize::from(vector.size)], to.0, sum.0, T0);
    }

    fn select_bits(&mut self, vector: &Vector) {
        let (n, m) = self.operands(vector);
        let d = self.read_vector(vector.rd, low(vector));
        let (mask, yes, no) = match vector.kind {
            K::SelectByResult => (d, n, m),
            K::InsertIfTrue => (m, n, d),
            _ => (m, d, n),
        };
        self.asm.avx(AND, T0.0, mask.0, yes);
        self.asm.avx(AND_NOT, T1.0, mask.0, no);
        let to = self.result(vector);
        self.asm.avx(OR, to.0, T0.0, T1);
    }

    fn multiply_accumulate(&mut self, vector: &Vector, n: Xmm, m: Xmm) {
        let size = usize::from(vector.size);
        let product = if size == 1 {
            MULTIPLY_PAIRS
        } else {
            MULTIPLY_WORDS
        };
        self.asm.avx(product, T0.0, n.0, m);
        let sum = self.read_vector(vector.rd, low(vector));
        let is_added = matches!(vector.kind, K::MultiplyAdd | K::ByLane(ByLane::MultiplyAdd));
        let table = if is_added { ADD } else { SUBTRACT };
        let to = self.result(vector);
        self.asm.avx(table[size], to.0, sum.0, T0);
    }

    fn shuffle(&mut self, vector: &Vector, mask: u128) {
        let n = self.read_vector(vector.rn, low(vector));
        self.load_constant(T0, mask);
        let to = self.result(vector);
        self.asm.avx(SHUFFLE_BYTES, to.0, n.0, T0);
    }

    fn constants(&mut self, vector: &Vector) {
        let half = u128::from(vector.number);
        let value = match vector.width {
            Width::Full => half | half << 64,
            _ => half,
        };
        if vector.kind == K::Constant {
            let to = self.write_clean(vector.rd, low(vector));
            return self.load_constant(to, value);
        }
        let d = self.read_vector(vector.rd, low(vector));
        self.load_constant(T0, value);
        let to = self.result(vector);
        match vector.kind {
            K::ConstantOr => self.asm.avx(OR, to.0, d.0, T0),
            _ => self.asm.avx(AND_NOT, to.0, T0.0, d),
        }
    }

    /// Shifts all lanes of `from` by a constant.
    fn shift_by(&mut self, to: Xmm, from: Xmm, size: u8, how: u8, by: u8) {
        self.asm.avx_constant(op(0x70 | size), how, to.0, from, by);
    }

    /// Fills wide lanes with the narrow ones the instruction reads.
    fn widen(&mut self, to: Xmm, from: Xmm, vector: &Vector, signed: bool) {
        let mut from = from;
        if vector.width == Width::Full {
            self.asm
                .avx_constant(SHIFT_BYTES, BYTES_RIGHT, to.0, from, 8);
            from = to;
        }
        let table = if signed { WIDEN_SIGNED } else { WIDEN_UNSIGNED };
        self.asm.avx(table[usize::from(vector.size)], to.0, 0, from);
    }

    fn shift(&mut self, vector: &Vector) {
        let by = vector.number as u8;
        let bits = 8 << vector.size;
        match vector.kind {
            K::ShiftLeftLong { .. } | K::ShiftLeftLongBySize => {
                let (signed, by) = match vector.kind {
                    K::ShiftLeftLong { signed } => (signed, by),
                    _ => (false, bits),
                };
                let n = self.read_vector(vector.rn, 4);
                self.widen(T0, n, vector, signed);
                let to = self.write_vector(vector.rd);
                match by {
                    0 => self.move_vector(to, T0),
                    by => self.shift_by(to, T0, vector.size + 1, SHIFT_LEFT, by),
                }
            }
            K::ShiftLeft if vector.size == 0 => {
                let n = self.read_vector(vector.rn, low(vector));
                self.shift_by(T0, n, 1, SHIFT_LEFT, by);
                self.load_constant(T1, replicate(0xff << by & 0xff, 0, true));
                let to = self.result(vector);
                self.asm.avx(AND, to.0, T0.0, T1);
            }
            K::ShiftLeft => {
                let n = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                self.shift_by(to, n, vector.size, SHIFT_LEFT, by);
            }
            K::ShiftRight {
                signed,
                accumulates,
                ..
            } => {
                let is_known = if signed {
                    matches!(vector.size, 1 | 2)
                } else {
                    vector.size > 0
                };
                if !is_known {
                    return self.assist();
                }
                let n = self.read_vector(vector.rn, low(vector));
                let how = if signed {
                    SHIFT_ARITHMETIC
                } else {
                    SHIFT_RIGHT
                };
                self.shift_by(T0, n, vector.size, how, by);
                self.accumulate_or_keep(vector, accumulates);
            }
            _ => self.assist(),
        }
    }

    fn narrow(&mut self, vector: &Vector) {
        let n = self.read_vector(vector.rn, 4);
        let mut from = n;
        if vector.kind != K::Narrow {
            self.shift_by(T0, n, vector.size + 1, SHIFT_RIGHT, vector.number as u8);
            from = T0;
        }
        let size = usize::from(vector.size);
        let mask = picks(|at| match at < 8 {
            true => (at >> size << (size + 1)) | at & ((1 << size) - 1),
            false => usize::MAX,
        });
        self.load_constant(T1, mask);
        self.asm.avx(SHUFFLE_BYTES, T0.0, from.0, T1);
        self.keep_half(vector);
    }

    /// Moves the lower half of `T0` to the half the instruction writes.
    fn keep_half(&mut self, vector: &Vector) {
        if vector.width == Width::Full {
            let old = self.read_vector(vector.rd, 3);
            let to = self.write_vector(vector.rd);
            self.asm.avx(ZIP_LOW[3], to.0, old.0, T0);
        } else {
            let to = self.write_low(vector.rd, 3);
            self.move_vector(to, T0);
        }
    }

    /// Makes wide lanes of two operands with narrow ones.
    fn long(&mut self, vector: &Vector, kind: K, signed: bool, n: Xmm, m: Xmm) {
        let wide = usize::from(vector.size) + 1;
        self.widen(T0, n, vector, signed);
        self.widen(T1, m, vector, signed);
        let op = match (kind, vector.size) {
            (K::AddLong { .. }, _) => ADD[wide],
            (K::SubtractLong { .. }, _) => SUBTRACT[wide],
            (_, 0) => MULTIPLY_PAIRS,
            (_, 1) => MULTIPLY_WORDS,
            _ if signed => MULTIPLY_LONG_SIGNED,
            _ => MULTIPLY_LONG_UNSIGNED,
        };
        self.asm.avx(op, T0.0, T0.0, T1);
        let table = match kind {
            K::MultiplyAddLong { .. } => ADD,
            K::MultiplySubtractLong { .. } => SUBTRACT,
            _ => {
                let to = self.write_vector(vector.rd);
                return self.move_vector(to, T0);
            }
        };
        let sum = self.read_vector(vector.rd, 4);
        let to = self.write_vector(vector.rd);
        self.asm.avx(table[wide], to.0, sum.0, T0);
    }

    /// Copies one lane into all of `to`.
    fn spread(&mut self, to: Xmm, from: Xmm, size: u8, lane: u8) {
        if size == 2 {
            return self
                .asm
                .avx_constant(PERMUTE_WORDS, to.0, 0, from, lane * 0b0101_0101);
        }
        let mut from = from;
        if lane != 0 {
            self.asm
                .avx_constant(SHIFT_BYTES, BYTES_RIGHT, to.0, from, lane << size);
            from = to;
        }
        self.asm.avx(SPREAD[usize::from(size)], to.0, 0, from);
    }

    fn by_lane(&mut self, vector: &Vector, kind: ByLane) {
        let is_float = matches!(
            kind,
            ByLane::FloatMultiply | ByLane::FloatMultiplyAdd | ByLane::FloatMultiplySubtract
        );
        let is_known = is_float
            || matches!(
                kind,
                ByLane::Multiply
                    | ByLane::MultiplyAdd
                    | ByLane::MultiplySubtract
                    | ByLane::MultiplyLong { .. }
                    | ByLane::MultiplyAddLong { .. }
                    | ByLane::MultiplySubtractLong { .. }
            );
        if !is_known {
            return self.assist();
        }
        let m = self.read_vector(vector.rm, 4);
        self.spread(T2, m, vector.size, vector.number as u8);
        let size = usize::from(vector.size);
        let float = FloatSize::of(vector.size);
        match kind {
            ByLane::FloatMultiply => {
                let n = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                self.asm.avx(self.float_op(vector, 0x59), to.0, n.0, T2);
            }
            ByLane::FloatMultiplyAdd | ByLane::FloatMultiplySubtract => {
                let n = self.read_vector(vector.rn, low(vector));
                let d = self.read_vector(vector.rd, low(vector));
                let code = match kind {
                    ByLane::FloatMultiplyAdd => 0xb8,
                    _ => 0xbc,
                };
                self.move_vector(T0, d);
                self.asm.avx(fused(float, code), T0.0, n.0, T2);
                self.keep(vector);
            }
            ByLane::Multiply => {
                let n = self.read_vector(vector.rn, low(vector));
                let product = if size == 1 {
                    MULTIPLY_PAIRS
                } else {
                    MULTIPLY_WORDS
                };
                let to = self.result(vector);
                self.asm.avx(product, to.0, n.0, T2);
            }
            ByLane::MultiplyAdd | ByLane::MultiplySubtract => {
                let n = self.read_vector(vector.rn, low(vector));
                self.multiply_accumulate(vector, n, T2);
            }
            ByLane::MultiplyLong { signed } => {
                let n = self.read_vector(vector.rn, 4);
                self.long(vector, K::MultiplyLong { signed }, signed, n, T2);
            }
            ByLane::MultiplyAddLong { signed } => {
                let n = self.read_vector(vector.rn, 4);
                self.long(vector, K::MultiplyAddLong { signed }, signed, n, T2);
            }
            ByLane::MultiplySubtractLong { signed } => {
                let n = self.read_vector(vector.rn, 4);
                self.long(vector, K::MultiplySubtractLong { signed }, signed, n, T2);
            }
            _ => {}
        }
    }

    fn copy(&mut self, vector: &Vector) {
        const EXTRACT: [Avx; 4] = [op3a(0x14), op3a(0x15), op3a(0x16), op3a(0x16).wide()];
        const INSERT: [Avx; 4] = [op3a(0x20), op(0xc4), op3a(0x22), op3a(0x22).wide()];
        let size = usize::from(vector.size);
        match vector.kind {
            K::CopyLane => {
                let n = self.read_vector(vector.rn, 4);
                self.spread(T0, n, vector.size, vector.number as u8);
                self.keep(vector);
            }
            K::CopyGeneral => {
                let from = self.read_or_zero(vector.rn, A);
                self.asm.avx(FROM_GENERAL.wide(), T0.0, 0, from);
                let to = self.result(vector);
                self.asm.avx(SPREAD[size], to.0, 0, T0);
            }
            K::InsertGeneral => {
                let from = self.read_or_zero(vector.rn, A);
                let old = self.read_vector(vector.rd, 4);
                let to = self.write_vector(vector.rd);
                self.asm
                    .avx_constant(INSERT[size], to.0, old.0, from, vector.number as u8);
            }
            K::InsertLane => {
                let n = self.read_vector(vector.rn, 4);
                let from = (vector.number >> 32) as u8;
                self.asm.avx_constant(EXTRACT[size], n.0, 0, A, from);
                let old = self.read_vector(vector.rd, 4);
                let to = self.write_vector(vector.rd);
                self.asm
                    .avx_constant(INSERT[size], to.0, old.0, A, vector.number as u8);
            }
            K::MoveToGeneral { signed } => {
                if vector.rd == 31 {
                    return;
                }
                let n = self.read_vector(vector.rn, 4);
                let to = self.write(vector.rd);
                self.asm
                    .avx_constant(EXTRACT[size], n.0, 0, to, vector.number as u8);
                if signed {
                    let wide = vector.width == Width::Full;
                    self.asm.load(vector.size, Some(wide), to, to);
                }
            }
            _ => {}
        }
    }

    fn permute(&mut self, vector: &Vector) {
        let size = usize::from(vector.size);
        let is_full = vector.width == Width::Full;
        let (n, m) = self.operands(vector);
        match vector.kind {
            K::ZipLow | K::ZipHigh if is_full => {
                let table = if vector.kind == K::ZipLow {
                    ZIP_LOW
                } else {
                    ZIP_HIGH
                };
                let to = self.result(vector);
                self.asm.avx(table[size], to.0, n.0, m);
            }
            K::ZipLow | K::ZipHigh => {
                self.asm.avx(ZIP_LOW[size], T0.0, n.0, m);
                if vector.kind == K::ZipHigh {
                    self.asm.avx_constant(SHIFT_BYTES, BYTES_RIGHT, T0.0, T0, 8);
                }
                self.keep(vector);
            }
            K::ExtractBytes if is_full => {
                let to = self.result(vector);
                self.asm
                    .avx_constant(ALIGN, to.0, m.0, n, vector.number as u8);
            }
            K::ExtractBytes => {
                self.asm.avx(ZIP_LOW[3], T0.0, n.0, m);
                self.asm
                    .avx_constant(SHIFT_BYTES, BYTES_RIGHT, T0.0, T0, vector.number as u8);
                self.keep(vector);
            }
            K::UnzipEven | K::UnzipOdd if is_full && size == 3 => {
                let table = if vector.kind == K::UnzipEven {
                    ZIP_LOW
                } else {
                    ZIP_HIGH
                };
                let to = self.result(vector);
                self.asm.avx(table[3], to.0, n.0, m);
            }
            K::UnzipEven | K::UnzipOdd if is_full && size == 2 => {
                let picked = if vector.kind == K::UnzipEven {
                    0x88
                } else {
                    0xdd
                };
                let to = self.result(vector);
                self.asm.avx_constant(SHUFFLE_WORDS, to.0, n.0, m, picked);
            }
            _ => self.pick_two(vector, n, m),
        }
    }

    /// Picks lanes out of two registers by the rules of the instruction.
    fn pick_two(&mut self, vector: &Vector, n: Xmm, m: Xmm) {
        const NOTHING: usize = usize::MAX;
        let size = usize::from(vector.size);
        let lanes = if vector.width == Width::Full { 16 } else { 8 } >> size;
        let from = |lane: usize| match vector.kind {
            K::UnzipEven => (lane >= lanes / 2, lane % (lanes / 2) * 2),
            K::UnzipOdd => (lane >= lanes / 2, lane % (lanes / 2) * 2 + 1),
            K::TransposeEven => (lane % 2 != 0, lane & !1),
            _ => (lane % 2 != 0, lane | 1),
        };
        let mask = |wanted: bool| {
            picks(|at| {
                let lane = at >> size;
                if lane >= lanes {
                    return NOTHING;
                }
                let (is_second, lane) = from(lane);
                match is_second == wanted {
                    true => lane << size | at & ((1 << size) - 1),
                    false => NOTHING,
                }
            })
        };
        let (first, second) = (mask(false), mask(true));
        self.load_constant(T0, first);
        self.asm.avx(SHUFFLE_BYTES, T0.0, n.0, T0);
        self.load_constant(T1, second);
        self.asm.avx(SHUFFLE_BYTES, T1.0, m.0, T1);
        self.asm.avx(OR, T0.0, T0.0, T1);
        self.keep(vector);
    }

    fn cipher(&mut self, vector: &Vector) {
        const ENCRYPT: Avx = op38(0xdc);
        const ENCRYPT_LAST: Avx = op38(0xdd);
        const DECRYPT_LAST: Avx = op38(0xdf);
        const INVERSE_MIX: Avx = op38(0xdb);
        let n = self.read_vector(vector.rn, 4);
        self.zero_vector(T1);
        match vector.kind {
            K::AesEncrypt | K::AesDecrypt => {
                let d = self.read_vector(vector.rd, 4);
                self.asm.avx(XOR, T0.0, d.0, n);
                let last = match vector.kind {
                    K::AesEncrypt => ENCRYPT_LAST,
                    _ => DECRYPT_LAST,
                };
                let to = self.write_vector(vector.rd);
                self.asm.avx(last, to.0, T0.0, T1);
            }
            K::AesMixColumns => {
                self.asm.avx(DECRYPT_LAST, T0.0, n.0, T1);
                let to = self.write_vector(vector.rd);
                self.asm.avx(ENCRYPT, to.0, T0.0, T1);
            }
            _ => {
                let to = self.write_vector(vector.rd);
                self.asm.avx(INVERSE_MIX, to.0, 0, n);
            }
        }
    }

    // Numbers with a point.

    /// The instruction for all lanes, or for the lowest one alone.
    fn float_op(&self, vector: &Vector, code: u8) -> Avx {
        let size = FloatSize::of(vector.size);
        match vector.width {
            Width::Scalar => scalar(size, code),
            _ => packed(size, code),
        }
    }

    fn emit_float_vector(&mut self, vector: &Vector) {
        let size = FloatSize::of(vector.size);
        if size == FloatSize::Half {
            return self.assist();
        }
        let is_scalar = vector.width == Width::Scalar;
        let simple = match vector.kind {
            K::FloatAdd => Some(0x58),
            K::FloatSubtract => Some(0x5c),
            K::FloatMultiply => Some(0x59),
            // What half registers have above their numbers must not trap.
            K::FloatDivide => Some(0x5e),
            _ => None,
        };
        if let Some(code) = simple {
            return self.simply(vector, packed(size, code));
        }
        match vector.kind {
            K::FloatMultiplyAdd | K::FloatMultiplySubtract => {
                let (n, m) = self.operands(vector);
                let d = self.read_vector(vector.rd, low(vector));
                let code = if vector.kind == K::FloatMultiplyAdd {
                    0xb8
                } else {
                    0xbc
                };
                self.move_vector(T0, d);
                self.asm.avx(fused(size, code), T0.0, n.0, m);
                self.keep(vector);
            }
            K::FloatMax | K::FloatMin => {
                let (n, m) = self.operands(vector);
                self.float_limit(size, vector.kind == K::FloatMax, n, m);
                self.float_unless_nan(size, n, m);
                self.keep(vector);
            }
            K::FloatMaxNumber | K::FloatMinNumber => {
                let (n, m) = self.operands(vector);
                self.lose_flags();
                self.float_limit(size, vector.kind == K::FloatMaxNumber, n, m);
                self.float_unordered(size, n, m);
                if vector.width != Width::Full {
                    self.asm.avx(MOVE_LOW, T1.0, 0, T1);
                }
                let done = self.asm.label();
                self.asm.avx(TEST, T1.0, 0, T1);
                let to = self.result(vector);
                self.assist_if(Test::If(Cc::NotEqual), done);
                self.move_vector(to, T0);
                self.asm.bind(done);
            }
            K::FloatAbsolute | K::FloatNegate => {
                let n = self.read_vector(vector.rn, low(vector));
                self.sign_mask(T0, size);
                let code = if vector.kind == K::FloatNegate {
                    0x57
                } else {
                    0x55
                };
                let to = self.result(vector);
                self.asm.avx(packed(size, code), to.0, T0.0, n);
            }
            K::FloatSquareRoot => {
                let n = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                self.asm.avx(packed(size, 0x51), to.0, 0, n);
            }
            K::FloatDifference => {
                let (n, m) = self.operands(vector);
                self.asm.avx(self.float_op(vector, 0x5c), T0.0, n.0, m);
                self.sign_mask(T1, size);
                let to = self.result(vector);
                self.asm.avx(packed(size, 0x55), to.0, T1.0, T0);
            }
            K::FloatRound(rounding) if round_mode(rounding).is_some() => {
                let mode = round_mode(rounding).unwrap_or(0);
                let n = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                let code = if size == FloatSize::Double {
                    0x09
                } else {
                    0x08
                };
                self.asm.avx_constant(op3a(code), to.0, 0, n, mode);
            }
            K::FloatAddPairs if vector.width == Width::Full => {
                let (n, m) = self.operands(vector);
                let to = self.result(vector);
                let prefix = match size {
                    FloatSize::Double => Prefix::P66,
                    _ => Prefix::F2,
                };
                self.asm.avx(Avx::new(prefix, Map::M0F, 0x7c), to.0, n.0, m);
            }
            K::FloatAddPairs if is_scalar => {
                let n = self.read_vector(vector.rn, 4);
                self.asm
                    .avx_constant(SHIFT_BYTES, BYTES_RIGHT, T0.0, n, 1 << power(size));
                let to = self.result(vector);
                self.asm.avx(scalar(size, 0x58), to.0, n.0, T0);
            }
            K::FloatEqual
            | K::FloatGreater
            | K::FloatGreaterOrEqual
            | K::FloatAbsoluteGreater
            | K::FloatAbsoluteGreaterOrEqual
            | K::FloatEqualZero
            | K::FloatGreaterThanZero
            | K::FloatGreaterOrEqualZero
            | K::FloatLessThanZero
            | K::FloatLessOrEqualZero => self.float_compare(vector, size),
            K::FloatReciprocalStep | K::FloatReciprocalRootStep => {
                self.float_step(vector, size);
            }
            K::IntegerToFloat { signed: true } if size == FloatSize::Single => {
                let n = self.read_vector(vector.rn, low(vector));
                let to = self.result(vector);
                self.asm
                    .avx(Avx::new(Prefix::None, Map::M0F, 0x5b), to.0, 0, n);
            }
            K::FloatToInteger { signed, rounding } if size == FloatSize::Single => {
                self.float_to_integers(vector, signed, rounding);
            }
            K::FloatWiden => {
                let n = self.read_vector(vector.rn, 4);
                let mut from = n;
                if vector.width == Width::Full {
                    self.asm.avx(ZIP_HIGH[3], T0.0, n.0, n);
                    from = T0;
                }
                let to = self.write_vector(vector.rd);
                self.asm
                    .avx(Avx::new(Prefix::None, Map::M0F, 0x5a), to.0, 0, from);
            }
            K::FloatNarrow { to_odd: false } => {
                let n = self.read_vector(vector.rn, 4);
                self.asm.avx(op(0x5a), T0.0, 0, n);
                self.keep_half(vector);
            }
            _ => self.assist(),
        }
    }

    fn float_compare(&mut self, vector: &Vector, size: FloatSize) {
        const COMPARE: u8 = 0xc2;
        const EQUAL: u8 = 0;
        const LESS: u8 = 1;
        const LESS_OR_EQUAL: u8 = 2;
        let is_with_zero = matches!(
            vector.kind,
            K::FloatEqualZero
                | K::FloatGreaterThanZero
                | K::FloatGreaterOrEqualZero
                | K::FloatLessThanZero
                | K::FloatLessOrEqualZero
        );
        let (mut n, mut m) = if is_with_zero {
            let n = self.read_vector(vector.rn, low(vector));
            self.zero_vector(T0);
            (n, T0)
        } else {
            self.operands(vector)
        };
        if matches!(
            vector.kind,
            K::FloatAbsoluteGreater | K::FloatAbsoluteGreaterOrEqual
        ) {
            self.sign_mask(T2, size);
            self.asm.avx(packed(size, 0x55), T0.0, T2.0, n);
            self.asm.avx(packed(size, 0x55), T1.0, T2.0, m);
            (n, m) = (T0, T1);
        }
        let (left, right, how) = match vector.kind {
            K::FloatEqual | K::FloatEqualZero => (n, m, EQUAL),
            K::FloatGreater | K::FloatGreaterThanZero | K::FloatAbsoluteGreater => (m, n, LESS),
            K::FloatLessThanZero => (n, m, LESS),
            K::FloatLessOrEqualZero => (n, m, LESS_OR_EQUAL),
            _ => (m, n, LESS_OR_EQUAL),
        };
        let to = self.result(vector);
        self.asm
            .avx_constant(packed(size, COMPARE), to.0, left.0, right, how);
    }

    /// The steps toward a reciprocal or a root. Where infinity meets zero the
    /// interpreter knows the answer.
    fn float_step(&mut self, vector: &Vector, size: FloatSize) {
        const SUBTRACT_PRODUCT: u8 = 0xbc;
        const COMPARE: u8 = 0xc2;
        const UNORDERED: u8 = 3;
        let (n, m) = self.operands(vector);
        let is_root = vector.kind == K::FloatReciprocalRootStep;
        let lanes = |value: f64| match size {
            FloatSize::Double => replicate(value.to_bits(), 3, true),
            _ => replicate((value as f32).to_bits().into(), 2, true),
        };
        self.lose_flags();
        self.load_constant(T0, lanes(if is_root { 3.0 } else { 2.0 }));
        self.asm.avx(fused(size, SUBTRACT_PRODUCT), T0.0, n.0, m);
        self.asm
            .avx_constant(packed(size, COMPARE), T1.0, T0.0, T0, UNORDERED);
        let _ = self.read_vector(vector.rd, low(vector));
        let done = self.asm.label();
        self.asm.avx(TEST, T1.0, 0, T1);
        let to = self.result(vector);
        self.assist_if(Test::If(Cc::NotEqual), done);
        if is_root {
            self.load_constant(T1, lanes(0.5));
            self.asm.avx(packed(size, 0x59), T0.0, T0.0, T1);
        }
        self.move_vector(to, T0);
        self.asm.bind(done);
    }

    fn float_to_integers(&mut self, vector: &Vector, signed: bool, rounding: Rounding) {
        const TRUNCATE: Avx = Avx::new(Prefix::F3, Map::M0F, 0x5b);
        const TOO_LARGE: u64 = 0x8000_0000;
        let Some(mode) = round_mode(rounding) else {
            return self.assist();
        };
        let n = self.read_vector(vector.rn, low(vector));
        self.lose_flags();
        let mut from = n;
        if vector.width != Width::Full {
            self.asm.avx(MOVE_LOW, T0.0, 0, n);
            from = T0;
            if vector.width == Width::Scalar {
                self.asm
                    .avx_constant(crate::translate::INSERT_SINGLE, T0.0, T0.0, n, 0b1110);
            }
        }
        if rounding != Rounding::TowardZero {
            self.asm.avx_constant(op3a(0x08), T0.0, 0, from, mode);
            from = T0;
        }
        self.asm.avx(TRUNCATE, T0.0, 0, from);
        let done = self.asm.label();
        self.load_constant(T1, replicate(TOO_LARGE, 2, true));
        if signed {
            self.asm.avx(self::EQUAL[2], T1.0, T0.0, T1);
        } else {
            self.asm.avx(AND, T1.0, T0.0, T1);
        }
        self.asm.avx(TEST, T1.0, 0, T1);
        let to = self.result(vector);
        self.assist_if(Test::If(Cc::NotEqual), done);
        self.move_vector(to, T0);
        self.asm.bind(done);
    }
}
