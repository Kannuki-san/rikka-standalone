use crate::cipher;
use crate::cpu::{Cpu, SATURATED};
use crate::execute::sign_extend;
use crate::float::{self, mask};
use crate::op::{ByLane, FloatSize, Rounding, Vector, VectorKind as K, Width};

const HALF: u128 = u64::MAX as u128;

/// A lane of a vector.
pub(crate) const fn get(vector: u128, size: u8, lane: usize) -> u64 {
    (vector >> (lane * (8 << size))) as u64 & mask(size)
}

pub(crate) const fn set(vector: &mut u128, size: u8, lane: usize, value: u64) {
    let at = lane * (8 << size);
    let clear = !((mask(size) as u128) << at);
    *vector = *vector & clear | ((value & mask(size)) as u128) << at;
}

pub(crate) fn replicate(value: u64, size: u8, full: bool) -> u128 {
    let lanes = if full { 16 } else { 8 } >> size;
    build(size, lanes, |_| value)
}

fn build(size: u8, lanes: usize, lane: impl Fn(usize) -> u64) -> u128 {
    (0..lanes).fold(0, |all, index| {
        all | u128::from(lane(index) & mask(size)) << (index * (8 << size))
    })
}

fn signed(value: u64, size: u8) -> i128 {
    i128::from(sign_extend(value, 8 << size) as i64)
}

fn number(value: u64, size: u8, is_signed: bool) -> i128 {
    match is_signed {
        true => signed(value, size),
        false => i128::from(value & mask(size)),
    }
}

/// Works out one instruction.
struct Work<'a> {
    vector: &'a Vector,
    rounding: Rounding,
    /// What the instruction reads: the old result, and both operands.
    d: u128,
    n: u128,
    m: u128,
    has_saturated: bool,
}

pub(crate) fn execute(cpu: &mut Cpu, vector: &Vector) {
    let register = |register: u8| usize::from(register);
    let (d, n) = (cpu.v[register(vector.rd)], cpu.v[register(vector.rn)]);
    match vector.kind {
        K::MoveToGeneral { signed } => {
            let value = get(n, vector.size, vector.number as usize);
            let value = if signed {
                sign_extend(value, 8 << vector.size)
            } else {
                value
            };
            let is_wide = vector.width == Width::Full;
            let value = if is_wide { value } else { value & mask(2) };
            return cpu.set(vector.rd, value);
        }
        K::CopyGeneral => {
            let full = vector.width == Width::Full;
            cpu.v[register(vector.rd)] = replicate(cpu.get(vector.rn), vector.size, full);
            return;
        }
        K::InsertGeneral => {
            let value = cpu.get(vector.rn);
            let place = &mut cpu.v[register(vector.rd)];
            return set(place, vector.size, vector.number as usize, value);
        }
        K::Lookup { keeps } => {
            let tables =
                (0..vector.number as usize).map(|by| cpu.v[(register(vector.rn) + by) % 32]);
            let tables: Vec<_> = tables.collect();
            let indices = cpu.v[register(vector.rm)];
            let lanes = if vector.width == Width::Full { 16 } else { 8 };
            cpu.v[register(vector.rd)] = build(0, lanes, |lane| {
                let index = get(indices, 0, lane) as usize;
                match tables.get(index / 16) {
                    Some(table) => get(*table, 0, index % 16),
                    None if keeps => get(d, 0, lane),
                    None => 0,
                }
            });
            return;
        }
        _ => {}
    }
    let mut work = Work {
        vector,
        rounding: Rounding::Nearest,
        d,
        n,
        m: cpu.v[register(vector.rm)],
        has_saturated: false,
    };
    work.rounding = cpu.rounding(match vector.kind {
        K::FloatRound(rounding) | K::FloatToInteger { rounding, .. } => rounding,
        _ => Rounding::Nearest,
    });
    let result = work.compute(vector.kind);
    if work.has_saturated {
        cpu.fpsr |= SATURATED;
    }
    cpu.v[register(vector.rd)] = result;
}

/// What an instruction with one lane does, as one with all of them does it.
fn of_all_lanes(kind: ByLane) -> K {
    match kind {
        ByLane::Multiply => K::Multiply,
        ByLane::MultiplyAdd => K::MultiplyAdd,
        ByLane::MultiplySubtract => K::MultiplySubtract,
        ByLane::MultiplyLong { signed } => K::MultiplyLong { signed },
        ByLane::MultiplyAddLong { signed } => K::MultiplyAddLong { signed },
        ByLane::MultiplySubtractLong { signed } => K::MultiplySubtractLong { signed },
        ByLane::MultiplyDoublingLong => K::MultiplyDoublingLong,
        ByLane::MultiplyDoublingAddLong => K::MultiplyDoublingAddLong,
        ByLane::MultiplyDoublingSubtractLong => K::MultiplyDoublingSubtractLong,
        ByLane::MultiplyDoublingHigh { rounds } => K::MultiplyDoublingHigh { rounds },
        ByLane::MultiplyDoublingHighAccumulate { subtracts } => {
            K::MultiplyDoublingHighAccumulate { subtracts }
        }
        ByLane::DotProduct { signed } => K::DotProduct { signed },
        ByLane::FloatMultiply => K::FloatMultiply,
        ByLane::FloatMultiplyExtended => K::FloatMultiplyExtended,
        ByLane::FloatMultiplyAdd => K::FloatMultiplyAdd,
        ByLane::FloatMultiplySubtract => K::FloatMultiplySubtract,
    }
}

impl Work<'_> {
    const fn size(&self) -> u8 {
        self.vector.size
    }

    const fn is_full(&self) -> bool {
        matches!(self.vector.width, Width::Full)
    }

    const fn lanes_of(&self, size: u8) -> usize {
        match self.vector.width {
            Width::Scalar => 1,
            Width::Half => 8 >> size,
            Width::Full => 16 >> size,
        }
    }

    const fn lanes(&self) -> usize {
        self.lanes_of(self.size())
    }

    const fn bits(&self) -> u32 {
        8 << self.size()
    }

    fn each(&self, lane: impl Fn(u64, u64, u64) -> u64) -> u128 {
        let size = self.size();
        build(size, self.lanes(), |index| {
            let of = |vector| get(vector, size, index);
            lane(of(self.d), of(self.n), of(self.m))
        })
    }

    /// Whether something holds for a lane, as ones or zeros in all its bits.
    fn test(&self, holds: impl Fn(u64, u64) -> bool) -> u128 {
        self.each(|_, n, m| if holds(n, m) { u64::MAX } else { 0 })
    }

    fn saturate(&mut self, value: i128, size: u8, is_signed: bool) -> u64 {
        let bits = 8 << size;
        let (least, most) = match is_signed {
            true => (-(1_i128 << (bits - 1)), (1_i128 << (bits - 1)) - 1),
            false => (0, (1_i128 << bits) - 1),
        };
        let kept = value.clamp(least, most);
        self.has_saturated |= kept != value;
        kept as u64 & mask(size)
    }

    fn each_saturating(
        &mut self,
        is_signed: bool,
        lane: impl Fn(&mut Self, u64, u64, u64) -> i128,
    ) -> u128 {
        let size = self.size();
        let mut result = 0;
        for index in 0..self.lanes() {
            let of = |vector| get(vector, size, index);
            let (d, n, m) = (of(self.d), of(self.n), of(self.m));
            let value = lane(self, d, n, m);
            let value = self.saturate(value, size, is_signed);
            set(&mut result, size, index, value);
        }
        result
    }

    /// The part of an operand instructions with wide results read.
    fn narrow_part(&self, vector: u128) -> u128 {
        if self.is_full() { vector >> 64 } else { vector }
    }

    /// Makes wide lanes out of narrow ones.
    fn long(&self, lane: impl Fn(u64, u64, u64) -> u64) -> u128 {
        let size = self.size();
        let (n, m) = (self.narrow_part(self.n), self.narrow_part(self.m));
        let lanes = if self.vector.width == Width::Scalar {
            1
        } else {
            8 >> size
        };
        build(size + 1, lanes, |index| {
            lane(
                get(self.d, size + 1, index),
                get(n, size, index),
                get(m, size, index),
            )
        })
    }

    fn long_saturating(&mut self, lane: impl Fn(&mut Self, i128, i128, i128) -> i128) -> u128 {
        let size = self.size();
        let (n, m) = (self.narrow_part(self.n), self.narrow_part(self.m));
        let lanes = if self.vector.width == Width::Scalar {
            1
        } else {
            8 >> size
        };
        let mut result = 0;
        for index in 0..lanes {
            let d = signed(get(self.d, size + 1, index), size + 1);
            let (n, m) = (get(n, size, index), get(m, size, index));
            let value = lane(self, d, signed(n, size), signed(m, size));
            let value = self.saturate(value, size + 1, true);
            set(&mut result, size + 1, index, value);
        }
        result
    }

    /// Puts narrow lanes into the half they belong in.
    fn narrowed(&self, half: u128) -> u128 {
        match self.is_full() {
            true => self.d & HALF | half << 64,
            false => half,
        }
    }

    fn narrow(&self, lane: impl Fn(u64, u64) -> u64) -> u128 {
        let size = self.size();
        let half = build(size, 8 >> size, |index| {
            lane(get(self.n, size + 1, index), get(self.m, size + 1, index))
        });
        self.narrowed(half)
    }

    fn narrow_saturating(&mut self, from: bool, to: bool, lane: impl Fn(i128) -> i128) -> u128 {
        let size = self.size();
        let lanes = if self.vector.width == Width::Scalar {
            1
        } else {
            8 >> size
        };
        let mut half = 0;
        for index in 0..lanes {
            let value = number(get(self.n, size + 1, index), size + 1, from);
            let value = self.saturate(lane(value), size, to);
            set(&mut half, size, index, value);
        }
        self.narrowed(half)
    }

    /// Joins neighbors, first those of one operand and then those of the other.
    fn pairs(&self, join: impl Fn(u64, u64) -> u64) -> u128 {
        let size = self.size();
        let lanes = self.lanes();
        if self.vector.width == Width::Scalar {
            return join(get(self.n, size, 0), get(self.n, size, 1)).into();
        }
        build(size, lanes, |index| {
            let from = if index < lanes / 2 { self.n } else { self.m };
            let at = index % (lanes / 2) * 2;
            join(get(from, size, at), get(from, size, at + 1))
        })
    }

    fn across(&self, join: impl Fn(u64, u64) -> u64) -> u128 {
        let size = self.size();
        let lanes = (0..self.lanes()).map(|index| get(self.n, size, index));
        lanes.reduce(join).unwrap_or(0).into()
    }

    /// Joins four numbers two by two, as the architecture orders it.
    fn across_floats(&self, join: impl Fn(FloatSize, u64, u64) -> u64) -> u128 {
        let of = |index| get(self.n, 2, index);
        let size = FloatSize::Single;
        join(size, join(size, of(0), of(1)), join(size, of(2), of(3))).into()
    }

    fn floats(&self, lane: impl Fn(FloatSize, u64, u64, u64) -> u64) -> u128 {
        let size = FloatSize::of(self.size());
        self.each(|d, n, m| lane(size, d, n, m))
    }

    fn compare(&self, holds: impl Fn(f64, f64) -> bool, is_absolute: bool, zero: bool) -> u128 {
        let size = self.size();
        let of = |value: u64| {
            let value = match size {
                2 => f64::from(f32::from_bits(value as u32)),
                _ => f64::from_bits(value),
            };
            if is_absolute { value.abs() } else { value }
        };
        self.test(|n, m| holds(of(n), if zero { 0.0 } else { of(m) }))
    }

    fn compute(&mut self, kind: K) -> u128 {
        let size = self.size();
        let bits = self.bits();
        let by = self.vector.number as u32;
        let whole = |value: u128| if self.is_full() { value } else { value & HALF };
        match kind {
            K::And => whole(self.n & self.m),
            K::AndNot => whole(self.n & !self.m),
            K::Or => whole(self.n | self.m),
            K::OrNot => whole(self.n | !self.m),
            K::Xor => whole(self.n ^ self.m),
            K::SelectByResult => whole(self.d & self.n | !self.d & self.m),
            K::InsertIfTrue => whole(self.m & self.n | !self.m & self.d),
            K::InsertIfFalse => whole(!self.m & self.n | self.m & self.d),
            K::Not => whole(!self.n),
            K::Constant => self.constant(),
            K::ConstantOr => whole(self.d | self.constant()),
            K::ConstantAndNot => whole(self.d & !self.constant()),
            K::Add => self.each(|_, n, m| n.wrapping_add(m)),
            K::Subtract => self.each(|_, n, m| n.wrapping_sub(m)),
            K::Multiply => self.each(|_, n, m| n.wrapping_mul(m)),
            K::MultiplyAdd => self.each(|d, n, m| d.wrapping_add(n.wrapping_mul(m))),
            K::MultiplySubtract => self.each(|d, n, m| d.wrapping_sub(n.wrapping_mul(m))),
            K::MultiplyPolynomial => self.each(|_, n, m| cipher::multiply_bits(n, m)),
            K::AddHalving { signed, rounds } => self.each(|_, n, m| {
                let sum = number(n, size, signed) + number(m, size, signed) + i128::from(rounds);
                (sum >> 1) as u64
            }),
            K::SubtractHalving { signed } => self
                .each(|_, n, m| ((number(n, size, signed) - number(m, size, signed)) >> 1) as u64),
            K::AddSaturating { signed } => self.each_saturating(signed, |_, _, n, m| {
                number(n, size, signed) + number(m, size, signed)
            }),
            K::SubtractSaturating { signed } => self.each_saturating(signed, |_, _, n, m| {
                number(n, size, signed) - number(m, size, signed)
            }),
            K::Greater { signed } => {
                self.test(|n, m| number(n, size, signed) > number(m, size, signed))
            }
            K::GreaterOrEqual { signed } => {
                self.test(|n, m| number(n, size, signed) >= number(m, size, signed))
            }
            K::Equal => self.test(|n, m| n == m),
            K::Test => self.test(|n, m| n & m != 0),
            K::Shift {
                signed,
                rounds,
                saturates: true,
            } => self.each_saturating(signed, |_, _, n, m| {
                shift(number(n, size, signed), m as i8, bits, rounds, true)
            }),
            K::Shift { signed, rounds, .. } => self.each(|_, n, m| {
                shift(number(n, size, signed), m as i8, bits, rounds, false) as u64
            }),
            K::Max { signed } => {
                self.each(|_, n, m| number(n, size, signed).max(number(m, size, signed)) as u64)
            }
            K::Min { signed } => {
                self.each(|_, n, m| number(n, size, signed).min(number(m, size, signed)) as u64)
            }
            K::Difference {
                signed,
                accumulates,
            } => self.each(|d, n, m| {
                let far = (number(n, size, signed) - number(m, size, signed)).unsigned_abs() as u64;
                if accumulates {
                    d.wrapping_add(far)
                } else {
                    far
                }
            }),
            K::MultiplyDoublingHigh { rounds } => self.each_saturating(true, |_, _, n, m| {
                doubled_high(signed(n, size) * signed(m, size), 0, bits, rounds)
            }),
            K::MultiplyDoublingHighAccumulate { subtracts } => {
                self.each_saturating(true, |_, d, n, m| {
                    let product = signed(n, size) * signed(m, size);
                    let product = if subtracts { -product } else { product };
                    doubled_high(product, signed(d, size), bits, true)
                })
            }
            K::DotProduct { signed } => self.each(|d, n, m| {
                let products = (0..4).map(|index| {
                    let of = |value: u64| number(value >> (index * 8), 0, signed);
                    of(n) * of(m)
                });
                d.wrapping_add(products.sum::<i128>() as u64)
            }),
            K::AddPairs => self.pairs(u64::wrapping_add),
            K::MaxPairs { signed } => self.pairs(|one, other| {
                number(one, size, signed).max(number(other, size, signed)) as u64
            }),
            K::MinPairs { signed } => self.pairs(|one, other| {
                number(one, size, signed).min(number(other, size, signed)) as u64
            }),
            K::ByLane(kind) => {
                self.m = replicate(get(self.m, size, by as usize), size, true);
                self.compute(of_all_lanes(kind))
            }
            K::AddAcross => self.across(u64::wrapping_add) & u128::from(mask(size)),
            K::AddAcrossLong { signed } => {
                let lanes = (0..self.lanes()).map(|index| get(self.n, size, index));
                let sum: i128 = lanes.map(|lane| number(lane, size, signed)).sum();
                u128::from(sum as u64 & mask(size + 1))
            }
            K::MaxAcross { signed } => self.across(|one, other| {
                number(one, size, signed).max(number(other, size, signed)) as u64 & mask(size)
            }),
            K::MinAcross { signed } => self.across(|one, other| {
                number(one, size, signed).min(number(other, size, signed)) as u64 & mask(size)
            }),
            _ => self.compute_one(kind),
        }
    }

    /// Instructions that mostly read one register.
    fn compute_one(&mut self, kind: K) -> u128 {
        let size = self.size();
        let bits = self.bits();
        let zero = |holds: fn(i128) -> bool| self.test(|n, _| holds(signed(n, size)));
        match kind {
            K::Reverse(group) => {
                let lanes = 1 << (group - size);
                build(size, self.lanes(), |index| {
                    get(self.n, size, index ^ (lanes - 1))
                })
            }
            K::ReverseBits => self.each(|_, n, _| u64::from((n as u8).reverse_bits())),
            K::Count => self.each(|_, n, _| n.count_ones().into()),
            K::LeadingZeros => self.each(|_, n, _| u64::from(n.leading_zeros() - (64 - bits))),
            K::LeadingSigns => self.each(|_, n, _| {
                let value = sign_extend(n, bits) as i64;
                u64::from(((value ^ (value >> 63)) as u64).leading_zeros() - (64 - bits) - 1)
            }),
            K::Absolute { saturates: false } => {
                self.each(|_, n, _| signed(n, size).unsigned_abs() as u64)
            }
            K::Absolute { .. } => self.each_saturating(true, |_, _, n, _| signed(n, size).abs()),
            K::Negate { saturates: false } => self.each(|_, n, _| n.wrapping_neg()),
            K::Negate { .. } => self.each_saturating(true, |_, _, n, _| -signed(n, size)),
            K::AddPairsLong {
                signed,
                accumulates,
            } => build(size + 1, self.lanes() / 2, |index| {
                let of = |by| number(get(self.n, size, index * 2 + by), size, signed);
                let sum = (of(0) + of(1)) as u64;
                match accumulates {
                    true => get(self.d, size + 1, index).wrapping_add(sum),
                    false => sum,
                }
            }),
            K::AddOtherSign { signed } => self.each_saturating(signed, |_, d, n, _| {
                number(d, size, signed) + number(n, size, !signed)
            }),
            K::GreaterThanZero => zero(|n| n > 0),
            K::GreaterOrEqualZero => zero(|n| n >= 0),
            K::EqualZero => zero(|n| n == 0),
            K::LessOrEqualZero => zero(|n| n <= 0),
            K::LessThanZero => zero(|n| n < 0),
            K::ReciprocalEstimate => {
                self.each(|_, n, _| float::integer_reciprocal_estimate(n as u32).into())
            }
            K::ReciprocalRootEstimate => {
                self.each(|_, n, _| float::integer_reciprocal_root_estimate(n as u32).into())
            }
            K::Narrow => self.narrow(|n, _| n),
            K::NarrowSaturating { signed } => self.narrow_saturating(signed, signed, |n| n),
            K::NarrowLosingSign => self.narrow_saturating(true, false, |n| n),
            K::ShiftLeftLongBySize => self.long(|_, n, _| n << bits),
            _ => self.compute_long(kind),
        }
    }

    /// Instructions whose lanes grow or shrink, and shifts by a constant.
    fn compute_long(&mut self, kind: K) -> u128 {
        let size = self.size();
        let bits = self.bits();
        let by = self.vector.number as u32;
        let wide = |join: fn(u64, u64) -> u64, signed: bool| {
            let m = self.narrow_part(self.m);
            build(size + 1, 8 >> size, |index| {
                let right = number(get(m, size, index), size, signed) as u64;
                join(get(self.n, size + 1, index), right)
            })
        };
        let long = |signed: bool, join: fn(u64, i128, i128) -> u64| {
            self.long(|d, n, m| join(d, number(n, size, signed), number(m, size, signed)))
        };
        let high = |join: fn(u64, u64) -> u64, rounds: bool| {
            let round = if rounds { 1 << (bits - 1) } else { 0 };
            self.narrow(|n, m| join(n, m).wrapping_add(round) >> bits)
        };
        match kind {
            K::AddLong { signed } => long(signed, |_, n, m| (n + m) as u64),
            K::SubtractLong { signed } => long(signed, |_, n, m| (n - m) as u64),
            K::AddWide { signed } => wide(u64::wrapping_add, signed),
            K::SubtractWide { signed } => wide(u64::wrapping_sub, signed),
            K::AddHigh { rounds } => high(u64::wrapping_add, rounds),
            K::SubtractHigh { rounds } => high(u64::wrapping_sub, rounds),
            K::DifferenceLong {
                signed,
                accumulates: false,
            } => long(signed, |_, n, m| (n - m).unsigned_abs() as u64),
            K::DifferenceLong { signed, .. } => long(signed, |d, n, m| {
                d.wrapping_add((n - m).unsigned_abs() as u64)
            }),
            K::MultiplyLong { signed } => long(signed, |_, n, m| (n * m) as u64),
            K::MultiplyAddLong { signed } => long(signed, |d, n, m| d.wrapping_add((n * m) as u64)),
            K::MultiplySubtractLong { signed } => {
                long(signed, |d, n, m| d.wrapping_sub((n * m) as u64))
            }
            K::MultiplyDoublingLong => self.long_saturating(|_, _, n, m| 2 * n * m),
            K::MultiplyDoublingAddLong => self.long_saturating(|work, d, n, m| {
                d + signed(work.saturate(2 * n * m, size + 1, true), size + 1)
            }),
            K::MultiplyDoublingSubtractLong => self.long_saturating(|work, d, n, m| {
                d - signed(work.saturate(2 * n * m, size + 1, true), size + 1)
            }),
            K::MultiplyPolynomialLong if size == 3 => {
                let (n, m) = (self.narrow_part(self.n), self.narrow_part(self.m));
                cipher::multiply_bits_wide(n as u64, m as u64)
            }
            K::MultiplyPolynomialLong => self.long(|_, n, m| cipher::multiply_bits(n, m)),
            K::ShiftLeft => self.each(|_, n, _| n << by),
            K::ShiftLeftInserting => self.each(|d, n, _| d & ((1 << by) - 1) | n << by),
            K::ShiftLeftSaturating { signed } => {
                self.each_saturating(signed, |_, _, n, _| number(n, size, signed) << by)
            }
            K::ShiftLeftLosingSign => {
                self.each_saturating(false, |_, _, n, _| signed(n, size) << by)
            }
            K::ShiftLeftLong { signed } => {
                self.long(|_, n, _| (number(n, size, signed) << by) as u64)
            }
            K::ShiftRight {
                signed,
                rounds,
                accumulates,
            } => self.each(|d, n, _| {
                let value = shift_right(number(n, size, signed), by, rounds) as u64;
                if accumulates {
                    d.wrapping_add(value)
                } else {
                    value
                }
            }),
            K::ShiftRightInserting => self.each(|d, n, _| {
                let kept = mask(size) & !(mask(size).checked_shr(by).unwrap_or(0));
                d & kept | n.checked_shr(by).unwrap_or(0)
            }),
            K::ShiftRightNarrow { rounds } => {
                self.narrow(|n, _| shift_right(n.into(), by, rounds) as u64)
            }
            K::ShiftRightNarrowSaturating { signed, rounds } => {
                self.narrow_saturating(signed, signed, |n| shift_right(n, by, rounds))
            }
            K::ShiftRightNarrowLosingSign { rounds } => {
                self.narrow_saturating(true, false, |n| shift_right(n, by, rounds))
            }
            _ => self.compute_float(kind),
        }
    }

    fn compute_float(&mut self, kind: K) -> u128 {
        let bits = self.bits();
        let size = self.size();
        let by = self.vector.number as i32;
        let rounding = self.rounding;
        let sign = FloatSize::of(size).sign();
        match kind {
            K::FloatAdd => self.floats(|size, _, n, m| float::add(size, n, m)),
            K::FloatSubtract => self.floats(|size, _, n, m| float::subtract(size, n, m)),
            K::FloatMultiply => self.floats(|size, _, n, m| float::multiply(size, n, m)),
            K::FloatMultiplyExtended => {
                self.floats(|size, _, n, m| float::multiply_extended(size, n, m))
            }
            K::FloatDivide => self.floats(|size, _, n, m| float::divide(size, n, m)),
            K::FloatMultiplyAdd => self.floats(float::multiply_add),
            K::FloatMultiplySubtract => {
                self.floats(|size, d, n, m| float::multiply_add(size, d, n ^ sign, m))
            }
            K::FloatMax => self.floats(|size, _, n, m| float::max(size, n, m)),
            K::FloatMin => self.floats(|size, _, n, m| float::min(size, n, m)),
            K::FloatMaxNumber => self.floats(|size, _, n, m| float::max_number(size, n, m)),
            K::FloatMinNumber => self.floats(|size, _, n, m| float::min_number(size, n, m)),
            K::FloatDifference => self.floats(|size, _, n, m| float::subtract(size, n, m) & !sign),
            K::FloatReciprocalStep => {
                self.floats(|size, _, n, m| float::reciprocal_step(size, n, m))
            }
            K::FloatReciprocalRootStep => {
                self.floats(|size, _, n, m| float::reciprocal_root_step(size, n, m))
            }
            K::FloatEqual => self.compare(|n, m| n == m, false, false),
            K::FloatGreater => self.compare(|n, m| n > m, false, false),
            K::FloatGreaterOrEqual => self.compare(|n, m| n >= m, false, false),
            K::FloatAbsoluteGreater => self.compare(|n, m| n > m, true, false),
            K::FloatAbsoluteGreaterOrEqual => self.compare(|n, m| n >= m, true, false),
            K::FloatGreaterThanZero => self.compare(|n, m| n > m, false, true),
            K::FloatGreaterOrEqualZero => self.compare(|n, m| n >= m, false, true),
            K::FloatEqualZero => self.compare(|n, m| n == m, false, true),
            K::FloatLessOrEqualZero => self.compare(|n, m| n <= m, false, true),
            K::FloatLessThanZero => self.compare(|n, m| n < m, false, true),
            K::FloatAddPairs => self.float_pairs(float::add),
            K::FloatMaxPairs => self.float_pairs(float::max),
            K::FloatMinPairs => self.float_pairs(float::min),
            K::FloatMaxNumberPairs => self.float_pairs(float::max_number),
            K::FloatMinNumberPairs => self.float_pairs(float::min_number),
            K::FloatMaxAcross => self.across_floats(float::max),
            K::FloatMinAcross => self.across_floats(float::min),
            K::FloatMaxNumberAcross => self.across_floats(float::max_number),
            K::FloatMinNumberAcross => self.across_floats(float::min_number),
            K::FloatAbsolute => self.floats(|_, _, n, _| n & !sign),
            K::FloatNegate => self.floats(|_, _, n, _| n ^ sign),
            K::FloatSquareRoot => self.floats(|size, _, n, _| float::square_root(size, n)),
            K::FloatRound(_) => self.floats(|size, _, n, _| float::round(size, n, rounding)),
            K::FloatToInteger { signed, .. } => {
                self.floats(|size, _, n, _| float::to_integer(size, n, bits, signed, rounding, 0))
            }
            K::FloatToFixed { signed } => self.floats(|size, _, n, _| {
                float::to_integer(size, n, bits, signed, Rounding::TowardZero, by)
            }),
            K::IntegerToFloat { signed } => self.from_integers(signed, 0),
            K::FixedToFloat { signed } => self.from_integers(signed, by),
            K::FloatReciprocalEstimate => {
                self.floats(|size, _, n, _| float::reciprocal_estimate(size, n))
            }
            K::FloatReciprocalRootEstimate => {
                self.floats(|size, _, n, _| float::reciprocal_root_estimate(size, n))
            }
            K::FloatReciprocalExponent => {
                self.floats(|size, _, n, _| float::reciprocal_exponent(size, n))
            }
            K::FloatNarrow { to_odd } => self.narrow_floats(to_odd),
            K::FloatWiden => {
                let (from, to) = (FloatSize::of(size), FloatSize::of(size + 1));
                self.long(|_, n, _| float::convert(from, to, n))
            }
            _ => self.move_lanes(kind),
        }
    }

    fn float_pairs(&self, join: impl Fn(FloatSize, u64, u64) -> u64) -> u128 {
        let size = FloatSize::of(self.size());
        self.pairs(|one, other| join(size, one, other))
    }

    fn from_integers(&self, signed: bool, fraction: i32) -> u128 {
        let bits = self.bits();
        self.floats(|size, _, n, _| {
            let value = if signed { sign_extend(n, bits) } else { n };
            float::from_integer(size, value, signed, fraction)
        })
    }

    fn narrow_floats(&self, to_odd: bool) -> u128 {
        let size = self.size();
        let (from, to) = (FloatSize::of(size + 1), FloatSize::of(size));
        let lane = |index| {
            let value = get(self.n, size + 1, index);
            match to_odd && !from.is_nan(value) {
                true => float::narrow_to_odd(f64::from_bits(value)).to_bits().into(),
                false => float::convert(from, to, value),
            }
        };
        let lanes = if self.vector.width == Width::Scalar {
            1
        } else {
            8 >> size
        };
        self.narrowed(build(size, lanes, lane))
    }

    fn constant(&self) -> u128 {
        let half = u128::from(self.vector.number);
        if self.is_full() {
            half | half << 64
        } else {
            half
        }
    }

    fn move_lanes(&self, kind: K) -> u128 {
        let size = self.size();
        let lanes = self.lanes();
        let half = lanes / 2;
        let number = self.vector.number as usize;
        let pick = |choose: &dyn Fn(usize) -> (bool, usize)| {
            build(size, lanes, |index| {
                let (is_second, at) = choose(index);
                get(if is_second { self.m } else { self.n }, size, at)
            })
        };
        match kind {
            K::CopyLane => build(size, lanes, |_| get(self.n, size, number)),
            K::InsertLane => {
                let mut result = self.d;
                let value = get(self.n, size, number >> 32);
                set(&mut result, size, number & 0xffff_ffff, value);
                result
            }
            K::ZipLow => pick(&|index| (index % 2 != 0, index / 2)),
            K::ZipHigh => pick(&|index| (index % 2 != 0, half + index / 2)),
            K::UnzipEven => pick(&|index| (index >= half, index % half * 2)),
            K::UnzipOdd => pick(&|index| (index >= half, index % half * 2 + 1)),
            K::TransposeEven => pick(&|index| (index % 2 != 0, index & !1)),
            K::TransposeOdd => pick(&|index| (index % 2 != 0, index | 1)),
            K::ExtractBytes if self.is_full() => {
                let by = number * 8;
                match by {
                    0 => self.n,
                    by => self.n >> by | self.m << (128 - by),
                }
            }
            K::ExtractBytes => {
                let both = self.n & HALF | self.m << 64;
                both >> (number * 8) & HALF
            }
            kind => cipher::digest(kind, self.d, self.n, self.m),
        }
    }
}

fn shift_right(value: i128, by: u32, rounds: bool) -> i128 {
    match (by, rounds) {
        (0, _) => value,
        (by, true) => (value + (1 << (by - 1))) >> by,
        (by, false) => value >> by,
    }
}

/// Shifts to the left, or to the right by a negative number.
fn shift(value: i128, by: i8, bits: u32, rounds: bool, saturates: bool) -> i128 {
    let amount = u32::from(by.unsigned_abs());
    if by < 0 {
        return shift_right(value, amount.min(126), rounds);
    }
    match (amount >= bits, saturates) {
        (true, false) => 0,
        (true, true) => value.signum() << 100,
        _ => value << amount,
    }
}

/// The upper half of twice a product, added to a number.
fn doubled_high(product: i128, sum: i128, bits: u32, rounds: bool) -> i128 {
    let round = if rounds { 1 << (bits - 1) } else { 0 };
    ((sum << bits) + 2 * product + round) >> bits
}
