use std::arch::x86_64::{
    __m128i, _MM_FROUND_TO_NEAREST_INT, _mm_cvtph_ps, _mm_cvtps_ph, _mm_cvtsd_f64,
    _mm_cvtsi32_si128, _mm_cvtsi128_si32, _mm_cvtss_f32, _mm_fmadd_sd, _mm_fmadd_ss, _mm_set_sd,
    _mm_set_ss,
};

use crate::cpu::Flags;
use crate::op::{FloatSize, Rounding};

/// The lowest bits of a register, as many as two to the power of `size` bytes
/// have.
pub(crate) const fn mask(size: u8) -> u64 {
    match size {
        0 => 0xff,
        1 => 0xffff,
        2 => 0xffff_ffff,
        _ => u64::MAX,
    }
}

impl FloatSize {
    pub(crate) const fn of(size: u8) -> Self {
        match size {
            1 => Self::Half,
            2 => Self::Single,
            _ => Self::Double,
        }
    }

    const fn bits(self) -> u32 {
        match self {
            Self::Half => 16,
            Self::Single => 32,
            Self::Double => 64,
        }
    }

    const fn fraction_bits(self) -> u32 {
        match self {
            Self::Half => 10,
            Self::Single => 23,
            Self::Double => 52,
        }
    }

    pub(crate) const fn sign(self) -> u64 {
        1 << (self.bits() - 1)
    }

    pub(crate) const fn cut(self, value: u64) -> u64 {
        value & (u64::MAX >> (64 - self.bits()))
    }

    const fn fraction(self) -> u64 {
        (1 << self.fraction_bits()) - 1
    }

    /// Infinity, whose exponent has no zeros.
    const fn infinity(self) -> u64 {
        (self.sign() - 1) & !self.fraction()
    }

    const fn quiet(self) -> u64 {
        1 << (self.fraction_bits() - 1)
    }

    /// What stands for no number when no operand gave one.
    const fn nothing(self) -> u64 {
        self.infinity() | self.quiet()
    }

    const fn magnitude(self, value: u64) -> u64 {
        value & (self.sign() - 1)
    }

    pub(crate) const fn is_nan(self, value: u64) -> bool {
        self.magnitude(value) > self.infinity()
    }

    const fn is_signaling(self, value: u64) -> bool {
        self.is_nan(value) && value & self.quiet() == 0
    }

    const fn is_infinite(self, value: u64) -> bool {
        self.magnitude(value) == self.infinity()
    }

    const fn is_zero(self, value: u64) -> bool {
        self.magnitude(value) == 0
    }

    fn constant(self, value: f64) -> u64 {
        narrow(self, value)
    }
}

/// The first operand that is no number, those that signal before the others.
fn nan_of<const COUNT: usize>(size: FloatSize, values: [u64; COUNT]) -> Option<u64> {
    let signaling = values.into_iter().find(|value| size.is_signaling(*value));
    let found = signaling.or_else(|| values.into_iter().find(|value| size.is_nan(*value)))?;
    Some(size.cut(found) | size.quiet())
}

/// A result, or what stands for none.
fn settled(size: FloatSize, value: u64) -> u64 {
    if size.is_nan(value) {
        size.nothing()
    } else {
        value
    }
}

/// Every number of a size is one of twice the precision too.
fn widen(size: FloatSize, value: u64) -> f64 {
    match size {
        FloatSize::Half => f64::from(from_half(value)),
        FloatSize::Single => f64::from(f32::from_bits(value as u32)),
        FloatSize::Double => f64::from_bits(value),
    }
}

fn narrow(size: FloatSize, value: f64) -> u64 {
    match size {
        FloatSize::Half => to_half(narrow_to_odd(value)),
        FloatSize::Single => u64::from((value as f32).to_bits()),
        FloatSize::Double => value.to_bits(),
    }
}

fn from_half(value: u64) -> f32 {
    #[target_feature(enable = "f16c")]
    fn widened(value: __m128i) -> f32 {
        _mm_cvtss_f32(_mm_cvtph_ps(value))
    }
    unsafe { widened(_mm_cvtsi32_si128(value as u16 as i32)) }
}

fn to_half(value: f32) -> u64 {
    #[target_feature(enable = "f16c")]
    fn narrowed(value: f32) -> i32 {
        _mm_cvtsi128_si32(_mm_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(_mm_set_ss(value)))
    }
    u64::from(unsafe { narrowed(value) } as u16)
}

/// Narrows so that a later rounding still sees whether something was lost.
pub(crate) fn narrow_to_odd(value: f64) -> f32 {
    let near = value as f32;
    if value.is_nan() || f64::from(near) == value {
        return near;
    }
    if near.is_infinite() {
        return f32::MAX.copysign(near);
    }
    let bits = near.to_bits();
    let is_beyond = f64::from(near).abs() > value.abs();
    f32::from_bits(if is_beyond { bits - 1 } else { bits } | 1)
}

macro_rules! arithmetic {
    ($name:ident, $operator:tt) => {
        pub(crate) fn $name(size: FloatSize, left: u64, right: u64) -> u64 {
            if let Some(nan) = nan_of(size, [left, right]) {
                return nan;
            }
            let result = match size {
                FloatSize::Half => narrow(size, widen(size, left) $operator widen(size, right)),
                FloatSize::Single => {
                    let of = |value: u64| f32::from_bits(value as u32);
                    (of(left) $operator of(right)).to_bits().into()
                }
                FloatSize::Double => {
                    (f64::from_bits(left) $operator f64::from_bits(right)).to_bits()
                }
            };
            settled(size, result)
        }
    };
}

arithmetic!(add, +);
arithmetic!(subtract, -);
arithmetic!(multiply, *);
arithmetic!(divide, /);

pub(crate) fn square_root(size: FloatSize, value: u64) -> u64 {
    if let Some(nan) = nan_of(size, [value]) {
        return nan;
    }
    let result = match size {
        FloatSize::Single => f32::from_bits(value as u32).sqrt().to_bits().into(),
        size => narrow(size, widen(size, value).sqrt()),
    };
    settled(size, result)
}

fn fused_single(sum: f32, left: f32, right: f32) -> f32 {
    #[target_feature(enable = "fma")]
    fn fused(sum: f32, left: f32, right: f32) -> f32 {
        _mm_cvtss_f32(_mm_fmadd_ss(
            _mm_set_ss(left),
            _mm_set_ss(right),
            _mm_set_ss(sum),
        ))
    }
    unsafe { fused(sum, left, right) }
}

fn fused_double(sum: f64, left: f64, right: f64) -> f64 {
    #[target_feature(enable = "fma")]
    fn fused(sum: f64, left: f64, right: f64) -> f64 {
        _mm_cvtsd_f64(_mm_fmadd_sd(
            _mm_set_sd(left),
            _mm_set_sd(right),
            _mm_set_sd(sum),
        ))
    }
    unsafe { fused(sum, left, right) }
}

fn fused(size: FloatSize, sum: u64, left: u64, right: u64) -> u64 {
    match size {
        FloatSize::Single => {
            let of = |value: u64| f32::from_bits(value as u32);
            fused_single(of(sum), of(left), of(right)).to_bits().into()
        }
        size => {
            let of = |value| widen(size, value);
            narrow(size, fused_double(of(sum), of(left), of(right)))
        }
    }
}

fn is_undecided(size: FloatSize, left: u64, right: u64) -> bool {
    size.is_infinite(left) && size.is_zero(right) || size.is_zero(left) && size.is_infinite(right)
}

/// `sum + left * right`, rounded once.
pub(crate) fn multiply_add(size: FloatSize, sum: u64, left: u64, right: u64) -> u64 {
    let nan = nan_of(size, [sum, left, right]);
    let is_quiet = ![sum, left, right]
        .into_iter()
        .any(|value| size.is_signaling(value));
    if is_quiet && size.is_nan(sum) && is_undecided(size, left, right) {
        return size.nothing();
    }
    nan.unwrap_or_else(|| settled(size, fused(size, sum, left, right)))
}

fn is_greater(size: FloatSize, left: u64, right: u64) -> bool {
    widen(size, left) > widen(size, right)
}

pub(crate) fn max(size: FloatSize, left: u64, right: u64) -> u64 {
    if let Some(nan) = nan_of(size, [left, right]) {
        return nan;
    }
    if size.is_zero(left) && size.is_zero(right) {
        return size.cut(left & right);
    }
    size.cut(if is_greater(size, left, right) {
        left
    } else {
        right
    })
}

pub(crate) fn min(size: FloatSize, left: u64, right: u64) -> u64 {
    if let Some(nan) = nan_of(size, [left, right]) {
        return nan;
    }
    if size.is_zero(left) && size.is_zero(right) {
        return size.cut(left | right);
    }
    size.cut(if is_greater(size, left, right) {
        right
    } else {
        left
    })
}

/// The number, if one of two is none that does not signal.
fn numbers(size: FloatSize, left: u64, right: u64, limit: u64) -> (u64, u64) {
    let is_quiet = |value| size.is_nan(value) && !size.is_signaling(value);
    match (is_quiet(left), is_quiet(right)) {
        (true, false) if !size.is_nan(right) => (limit, right),
        (false, true) if !size.is_nan(left) => (left, limit),
        _ => (left, right),
    }
}

pub(crate) fn max_number(size: FloatSize, left: u64, right: u64) -> u64 {
    let (left, right) = numbers(size, left, right, size.infinity() | size.sign());
    max(size, left, right)
}

pub(crate) fn min_number(size: FloatSize, left: u64, right: u64) -> u64 {
    let (left, right) = numbers(size, left, right, size.infinity());
    min(size, left, right)
}

pub(crate) fn compare(size: FloatSize, left: u64, right: u64) -> Flags {
    let (left, right) = (widen(size, left), widen(size, right));
    match left.partial_cmp(&right) {
        None => Flags::from_bits(0b0011),
        Some(std::cmp::Ordering::Equal) => Flags::from_bits(0b0110),
        Some(std::cmp::Ordering::Less) => Flags::from_bits(0b1000),
        Some(std::cmp::Ordering::Greater) => Flags::from_bits(0b0010),
    }
}

fn round_number(value: f64, rounding: Rounding) -> f64 {
    match rounding {
        Rounding::Nearest | Rounding::Current => value.round_ties_even(),
        Rounding::Up => value.ceil(),
        Rounding::Down => value.floor(),
        Rounding::TowardZero => value.trunc(),
        Rounding::Away => value.round(),
    }
}

pub(crate) fn round(size: FloatSize, value: u64, rounding: Rounding) -> u64 {
    nan_of(size, [value])
        .unwrap_or_else(|| narrow(size, round_number(widen(size, value), rounding)))
}

pub(crate) fn convert(from: FloatSize, to: FloatSize, value: u64) -> u64 {
    if !from.is_nan(value) {
        return narrow(to, widen(from, value));
    }
    let sign = if value & from.sign() != 0 {
        to.sign()
    } else {
        0
    };
    let fraction = value & from.fraction();
    let (had, has) = (from.fraction_bits(), to.fraction_bits());
    let fraction = match has >= had {
        true => fraction << (has - had),
        false => fraction >> (had - has),
    };
    sign | to.nothing() | fraction
}

/// Makes a whole number of `value` times two to the power of `fraction`. What
/// is too large becomes the largest there is.
pub(crate) fn to_integer(
    size: FloatSize,
    value: u64,
    bits: u32,
    is_signed: bool,
    rounding: Rounding,
    fraction: i32,
) -> u64 {
    let value = widen(size, value) * 2_f64.powi(fraction);
    let value = round_number(value, rounding);
    match (bits, is_signed) {
        (64, true) => value as i64 as u64,
        (64, false) => value as u64,
        (32, true) => value as i32 as u32 as u64,
        (32, false) => value as u32 as u64,
        (_, true) => value as i16 as u16 as u64,
        (_, false) => value as u16 as u64,
    }
}

pub(crate) fn from_integer(size: FloatSize, value: u64, is_signed: bool, fraction: i32) -> u64 {
    let scale = 2_f64.powi(-fraction);
    match size {
        FloatSize::Single => {
            let value = if is_signed {
                value as i64 as f32
            } else {
                value as f32
            };
            (value * scale as f32).to_bits().into()
        }
        size => {
            let value = if is_signed {
                value as i64 as f64
            } else {
                value as f64
            };
            narrow(size, value * scale)
        }
    }
}

/// `left * right`, where infinity times zero is two.
pub(crate) fn multiply_extended(size: FloatSize, left: u64, right: u64) -> u64 {
    match is_undecided(size, left, right) {
        true => size.constant(2.0) | (left ^ right) & size.sign(),
        false => multiply(size, left, right),
    }
}

/// `2 - left * right`, a step toward one by `right`.
pub(crate) fn reciprocal_step(size: FloatSize, left: u64, right: u64) -> u64 {
    let left = left ^ size.sign();
    match is_undecided(size, left, right) {
        true => size.constant(2.0),
        false => multiply_add_of(size, size.constant(2.0), left, right),
    }
}

/// `(3 - left * right) / 2`.
pub(crate) fn reciprocal_root_step(size: FloatSize, left: u64, right: u64) -> u64 {
    let left = left ^ size.sign();
    if is_undecided(size, left, right) {
        return size.constant(1.5);
    }
    let result = multiply_add_of(size, size.constant(3.0), left, right);
    match size.is_nan(result) || size.is_infinite(result) {
        true => result,
        false => narrow(size, widen(size, result) / 2.0),
    }
}

fn multiply_add_of(size: FloatSize, constant: u64, left: u64, right: u64) -> u64 {
    nan_of(size, [left, right]).unwrap_or_else(|| settled(size, fused(size, constant, left, right)))
}

/// One divided by a number from 256 to 511, each standing for a half and more.
fn estimate(scaled: u64) -> u64 {
    let divisor = scaled * 2 + 1;
    ((1 << 19) / divisor).div_ceil(2)
}

/// The same for the root, of numbers from 128 to 511.
fn root_estimate(scaled: u64) -> u64 {
    let value = match scaled < 256 {
        true => scaled * 2 + 1,
        false => ((scaled >> 1 << 1) + 1) * 2,
    };
    let mut result = 512;
    while value * (result + 1) * (result + 1) < 1 << 28 {
        result += 1;
    }
    (result + 1) / 2
}

/// Splits a number into its exponent and its fraction with 52 bits.
fn split(size: FloatSize, value: u64) -> (i64, u64) {
    let bits = size.fraction_bits();
    let exponent = size.magnitude(value) >> bits;
    (exponent as i64, (value & size.fraction()) << (52 - bits))
}

fn join(size: FloatSize, sign: u64, exponent: i64, fraction: u64) -> u64 {
    let bits = size.fraction_bits();
    sign | (exponent as u64) << bits | fraction >> (52 - bits)
}

const TOP: u64 = 1 << 51;
const FRACTION: u64 = (1 << 52) - 1;

fn largest_exponent(size: FloatSize) -> i64 {
    (size.infinity() >> size.fraction_bits()) as i64
}

pub(crate) fn reciprocal_estimate(size: FloatSize, value: u64) -> u64 {
    if let Some(nan) = nan_of(size, [value]) {
        return nan;
    }
    let sign = value & size.sign();
    if size.is_infinite(value) {
        return sign;
    }
    let too_small = 1 << (size.fraction_bits() - 2);
    if size.magnitude(value) < too_small {
        return sign | size.infinity();
    }
    let (mut exponent, mut fraction) = split(size, value);
    if exponent == 0 {
        let (from, by) = if fraction & TOP != 0 { (0, 1) } else { (-1, 2) };
        exponent = from;
        fraction = (fraction << by) & FRACTION;
    }
    let found = estimate(256 | fraction >> 44) & 0xff;
    let mut fraction = found << 44;
    let mut exponent = largest_exponent(size) - 2 - exponent;
    if exponent == 0 {
        fraction = TOP | fraction >> 1;
    } else if exponent == -1 {
        fraction = TOP >> 1 | fraction >> 2;
        exponent = 0;
    }
    join(size, sign, exponent, fraction)
}

pub(crate) fn reciprocal_root_estimate(size: FloatSize, value: u64) -> u64 {
    if let Some(nan) = nan_of(size, [value]) {
        return nan;
    }
    let sign = value & size.sign();
    if size.is_zero(value) {
        return sign | size.infinity();
    }
    if sign != 0 {
        return size.nothing();
    }
    if size.is_infinite(value) {
        return 0;
    }
    let (mut exponent, mut fraction) = split(size, value);
    if exponent == 0 {
        while fraction & TOP == 0 {
            fraction <<= 1;
            exponent -= 1;
        }
        fraction = fraction << 1 & FRACTION;
    }
    let scaled = match exponent & 1 {
        0 => 256 | fraction >> 44,
        _ => 128 | fraction >> 45,
    };
    let found = root_estimate(scaled) & 0xff;
    let bias = largest_exponent(size) / 2;
    let exponent = (3 * bias - 1 - exponent) / 2;
    join(size, 0, exponent, found << 44)
}

pub(crate) fn reciprocal_exponent(size: FloatSize, value: u64) -> u64 {
    if let Some(nan) = nan_of(size, [value]) {
        return nan;
    }
    let sign = value & size.sign();
    let exponent = value & size.infinity();
    match exponent {
        0 => sign | (largest_exponent(size) as u64 - 1) << size.fraction_bits(),
        exponent => sign | !exponent & size.infinity(),
    }
}

/// The estimate of whole numbers that stand for fractions.
pub(crate) fn integer_reciprocal_estimate(value: u32) -> u32 {
    match value >> 31 {
        0 => u32::MAX,
        _ => (estimate(u64::from(value >> 23)) << 23) as u32,
    }
}

pub(crate) fn integer_reciprocal_root_estimate(value: u32) -> u32 {
    match value >> 30 {
        0 => u32::MAX,
        _ => (root_estimate(u64::from(value >> 23)) << 23) as u32,
    }
}
