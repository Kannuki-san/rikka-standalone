use crate::decode::Word;
use crate::op::{
    ByLane, FloatBinary, FloatSize, FloatUnary, Op, Rounding, Vector, VectorKind, Width,
};

pub(crate) fn decode(word: Word) -> Option<Op> {
    match (word.bits(28, 4), word.bit(24)) {
        (0b0001 | 0b1001, _) if word.bits(24, 5) >= 0b11110 => floats(word),
        (0b0101 | 0b0111, _) => vectors(word, true),
        (0b0000 | 0b0010 | 0b0100 | 0b0110, _) => vectors(word, false),
        _ => None,
    }
}

const fn float_size(bits: u32) -> Option<FloatSize> {
    match bits {
        0 => Some(FloatSize::Single),
        1 => Some(FloatSize::Double),
        3 => Some(FloatSize::Half),
        _ => None,
    }
}

/// A number with a point out of eight bits, as those of a size have it.
const fn expand(size: FloatSize, bits: u32) -> u64 {
    let bits = bits as u64;
    let sign = bits >> 7 & 1;
    let high = bits >> 6 & 1;
    let middle = bits >> 4 & 3;
    let fraction = bits & 15;
    match size {
        FloatSize::Half => {
            sign << 15 | (high ^ 1) << 14 | (high * 3) << 12 | middle << 10 | fraction << 6
        }
        FloatSize::Single => {
            sign << 31 | (high ^ 1) << 30 | (high * 0x1f) << 25 | middle << 23 | fraction << 19
        }
        FloatSize::Double => {
            sign << 63 | (high ^ 1) << 62 | (high * 0xff) << 54 | middle << 52 | fraction << 48
        }
    }
}

const fn rounding(bits: u32) -> Rounding {
    match bits {
        0 => Rounding::Nearest,
        1 => Rounding::Up,
        2 => Rounding::Down,
        _ => Rounding::TowardZero,
    }
}

fn floats(word: Word) -> Option<Op> {
    let (rd, rn, rm) = (word.rd(), word.rn(), word.rm());
    let wide = word.bit(31);
    let kind = word.bits(22, 2);
    if word.bit(24) {
        if wide {
            return None;
        }
        return Some(Op::FloatFused {
            size: float_size(kind)?,
            negates_product: word.bit(21) != word.bit(15),
            negates_sum: word.bit(21),
            rd,
            rn,
            rm,
            ra: word.ra(),
        });
    }
    if !word.bit(21) {
        return fixed(word);
    }
    if word.bits(10, 6) == 0 {
        return float_integer(word);
    }
    if wide {
        return None;
    }
    let size = float_size(kind)?;
    Some(match word.bits(10, 2) {
        1 => Op::FloatCompareIf {
            size,
            rn,
            rm,
            condition: word.condition(12),
            otherwise: word.bits(0, 4) as u8,
        },
        2 => Op::FloatBinary {
            size,
            kind: match word.bits(12, 4) {
                0 => FloatBinary::Multiply,
                1 => FloatBinary::Divide,
                2 => FloatBinary::Add,
                3 => FloatBinary::Subtract,
                4 => FloatBinary::Max,
                5 => FloatBinary::Min,
                6 => FloatBinary::MaxNumber,
                7 => FloatBinary::MinNumber,
                8 => FloatBinary::NegateMultiply,
                _ => return None,
            },
            rd,
            rn,
            rm,
        },
        3 => Op::FloatSelect {
            size,
            rd,
            rn,
            rm,
            condition: word.condition(12),
        },
        _ if word.bit(12) => {
            if rn != 0 {
                return None;
            }
            Op::FloatConstant {
                size,
                rd,
                bits: expand(size, word.bits(13, 8)),
            }
        }
        _ if word.bit(13) => {
            if word.bits(14, 2) != 0 || word.bits(0, 3) != 0 {
                return None;
            }
            Op::FloatCompare {
                size,
                rn,
                rm: (!word.bit(3)).then_some(rm),
            }
        }
        _ if word.bit(14) => return float_unary(word, size),
        _ => return None,
    })
}

fn float_unary(word: Word, size: FloatSize) -> Option<Op> {
    let (rd, rn) = (word.rd(), word.rn());
    let kind = match word.bits(15, 6) {
        0 => FloatUnary::Move,
        1 => FloatUnary::Absolute,
        2 => FloatUnary::Negate,
        3 => FloatUnary::SquareRoot,
        code @ (4 | 5 | 7) => {
            let to = float_size(code & 3)?;
            return (to != size).then_some(Op::FloatConvert {
                from: size,
                to,
                rd,
                rn,
            });
        }
        code @ 8..=11 => FloatUnary::Round(rounding(code - 8)),
        12 => FloatUnary::Round(Rounding::Away),
        14 | 15 => FloatUnary::Round(Rounding::Current),
        _ => return None,
    };
    Some(Op::FloatUnary { size, kind, rd, rn })
}

fn fixed(word: Word) -> Option<Op> {
    let (rd, rn, wide) = (word.rd(), word.rn(), word.bit(31));
    let size = float_size(word.bits(22, 2))?;
    let fraction = 64 - word.bits(10, 6) as u8;
    if !wide && fraction > 32 {
        return None;
    }
    let is_signed = !word.bit(16);
    Some(match word.bits(17, 4) {
        0b0001 => Op::IntegerToFloat {
            size,
            wide,
            is_signed,
            fraction,
            rd,
            rn,
        },
        0b1100 => Op::FloatToInteger {
            size,
            wide,
            is_signed,
            rounding: Rounding::TowardZero,
            fraction,
            rd,
            rn,
        },
        _ => return None,
    })
}

fn float_integer(word: Word) -> Option<Op> {
    let (rd, rn, wide) = (word.rd(), word.rn(), word.bit(31));
    let kind = word.bits(22, 2);
    let (mode, code) = (word.bits(19, 2), word.bits(16, 3));
    if code >= 6 {
        let (size, high) = match (wide, kind, mode) {
            (false, 0, 0) => (2, false),
            (true, 1, 0) => (3, false),
            (true, 2, 1) => (3, true),
            (_, 3, 0) => (1, false),
            _ => return None,
        };
        return Some(match code {
            6 => Op::MoveFromVector { size, high, rd, rn },
            _ => Op::MoveToVector { size, high, rd, rn },
        });
    }
    let size = float_size(kind)?;
    let is_signed = code & 1 == 0;
    let rounding = match (code, mode) {
        (0 | 1, mode) => rounding(mode),
        (4 | 5, 0) => Rounding::Away,
        (2 | 3, 0) => {
            return Some(Op::IntegerToFloat {
                size,
                wide,
                is_signed,
                fraction: 0,
                rd,
                rn,
            });
        }
        _ => return None,
    };
    Some(Op::FloatToInteger {
        size,
        wide,
        is_signed,
        rounding,
        fraction: 0,
        rd,
        rn,
    })
}

fn vectors(word: Word, is_scalar: bool) -> Option<Op> {
    let width = match (is_scalar, word.bit(30)) {
        (true, _) => Width::Scalar,
        (false, false) => Width::Half,
        (false, true) => Width::Full,
    };
    let plain = Vector {
        kind: VectorKind::And,
        size: word.bits(22, 2) as u8,
        width,
        rd: word.rd(),
        rn: word.rn(),
        rm: word.rm(),
        number: 0,
    };
    let vector = if word.bit(24) {
        match (word.bit(10), word.bit(23), word.bits(19, 4)) {
            (false, ..) => by_lane(word, plain)?,
            (true, false, 0) if !is_scalar => constant(word, plain)?,
            (true, false, 1..) => shift(word, plain)?,
            _ => return None,
        }
    } else if word.bit(21) {
        match (word.bits(10, 2), word.bits(17, 4)) {
            (1 | 3, _) => three_same(word, plain)?,
            (0, _) => three_different(word, plain)?,
            (_, 0b0000) => two_misc(word, plain)?,
            (_, 0b1000) => across(word, plain)?,
            (_, 0b0100) => digest(word, plain)?,
            _ => return None,
        }
    } else if word.bit(15) {
        if !word.bit(10) {
            return None;
        }
        three_same_extra(word, plain)?
    } else if is_scalar && !word.bit(10) {
        digest_three(word, plain)?
    } else if word.bit(10) {
        copy(word, plain)?
    } else if word.bit(29) {
        if plain.size != 0 || width == Width::Half && word.bits(11, 4) > 7 {
            return None;
        }
        Vector {
            kind: VectorKind::ExtractBytes,
            number: word.bits(11, 4).into(),
            ..plain
        }
    } else if word.bit(11) {
        permute(word, plain)?
    } else {
        if plain.size != 0 {
            return None;
        }
        Vector {
            kind: VectorKind::Lookup {
                keeps: word.bit(12),
            },
            number: u64::from(word.bits(13, 2)) + 1,
            ..plain
        }
    };
    let is_whole = width != Width::Half || vector.size < 3 || !needs_two_lanes(vector.kind);
    is_whole.then_some(Op::Vector(vector))
}

/// Whether half a register is too short for one whole lane of 64 bits.
const fn needs_two_lanes(kind: VectorKind) -> bool {
    !matches!(
        kind,
        VectorKind::And
            | VectorKind::AndNot
            | VectorKind::Or
            | VectorKind::OrNot
            | VectorKind::Xor
            | VectorKind::SelectByResult
            | VectorKind::InsertIfTrue
            | VectorKind::InsertIfFalse
            | VectorKind::Constant
            | VectorKind::ConstantOr
            | VectorKind::ConstantAndNot
            | VectorKind::InsertGeneral
            | VectorKind::InsertLane
            | VectorKind::MoveToGeneral { .. }
            | VectorKind::MultiplyPolynomialLong
            | VectorKind::ExtractBytes
    )
}

fn three_same(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let signed = !word.bit(29);
    let is_scalar = plain.width == Width::Scalar;
    let code = word.bits(11, 5);
    if code >= 0b11000 {
        return float_same(word, plain, code);
    }
    let size = plain.size;
    let kind = match (code, signed) {
        (0b00000, _) => K::AddHalving {
            signed,
            rounds: false,
        },
        (0b00001, _) => K::AddSaturating { signed },
        (0b00010, _) => K::AddHalving {
            signed,
            rounds: true,
        },
        (0b00011, _) => {
            let kind = match (signed, size) {
                (true, 0) => K::And,
                (true, 1) => K::AndNot,
                (true, 2) => K::Or,
                (true, _) => K::OrNot,
                (false, 0) => K::Xor,
                (false, 1) => K::SelectByResult,
                (false, 2) => K::InsertIfTrue,
                (false, _) => K::InsertIfFalse,
            };
            return (!is_scalar).then_some(Vector {
                kind,
                size: 3,
                ..plain
            });
        }
        (0b00100, _) => K::SubtractHalving { signed },
        (0b00101, _) => K::SubtractSaturating { signed },
        (0b00110, _) => K::Greater { signed },
        (0b00111, _) => K::GreaterOrEqual { signed },
        (0b01000..=0b01011, _) => K::Shift {
            signed,
            rounds: code & 2 != 0,
            saturates: code & 1 != 0,
        },
        (0b01100, _) => K::Max { signed },
        (0b01101, _) => K::Min { signed },
        (0b01110 | 0b01111, _) => K::Difference {
            signed,
            accumulates: code & 1 != 0,
        },
        (0b10000, true) => K::Add,
        (0b10000, false) => K::Subtract,
        (0b10001, true) => K::Test,
        (0b10001, false) => K::Equal,
        (0b10010, true) => K::MultiplyAdd,
        (0b10010, false) => K::MultiplySubtract,
        (0b10011, true) => K::Multiply,
        (0b10011, false) => K::MultiplyPolynomial,
        (0b10100, _) => K::MaxPairs { signed },
        (0b10101, _) => K::MinPairs { signed },
        (0b10110, _) => K::MultiplyDoublingHigh { rounds: !signed },
        (0b10111, true) => K::AddPairs,
        _ => return None,
    };
    let is_known = match kind {
        K::AddSaturating { .. }
        | K::SubtractSaturating { .. }
        | K::Shift {
            saturates: true, ..
        } => true,
        K::Shift { .. }
        | K::Greater { .. }
        | K::GreaterOrEqual { .. }
        | K::Add
        | K::Subtract
        | K::Test
        | K::Equal => !is_scalar || size == 3,
        K::AddPairs => !is_scalar,
        K::MultiplyDoublingHigh { .. } => matches!(size, 1 | 2),
        K::MultiplyPolynomial => !is_scalar && size == 0,
        _ => !is_scalar && size != 3,
    };
    is_known.then_some(Vector { kind, ..plain })
}

fn float_same(word: Word, plain: Vector, code: u32) -> Option<Vector> {
    use VectorKind as K;
    let is_scalar = plain.width == Width::Scalar;
    let kind = match (code & 7, word.bit(29), word.bit(23)) {
        (0, false, false) => K::FloatMaxNumber,
        (0, false, true) => K::FloatMinNumber,
        (0, true, false) => K::FloatMaxNumberPairs,
        (0, true, true) => K::FloatMinNumberPairs,
        (1, false, false) => K::FloatMultiplyAdd,
        (1, false, true) => K::FloatMultiplySubtract,
        (2, false, false) => K::FloatAdd,
        (2, false, true) => K::FloatSubtract,
        (2, true, false) => K::FloatAddPairs,
        (2, true, true) => K::FloatDifference,
        (3, false, false) => K::FloatMultiplyExtended,
        (3, true, false) => K::FloatMultiply,
        (4, false, false) => K::FloatEqual,
        (4, true, false) => K::FloatGreaterOrEqual,
        (4, true, true) => K::FloatGreater,
        (5, true, false) => K::FloatAbsoluteGreaterOrEqual,
        (5, true, true) => K::FloatAbsoluteGreater,
        (6, false, false) => K::FloatMax,
        (6, false, true) => K::FloatMin,
        (6, true, false) => K::FloatMaxPairs,
        (6, true, true) => K::FloatMinPairs,
        (7, false, false) => K::FloatReciprocalStep,
        (7, false, true) => K::FloatReciprocalRootStep,
        (7, true, false) => K::FloatDivide,
        _ => return None,
    };
    let is_known = !is_scalar
        || matches!(
            kind,
            K::FloatDifference
                | K::FloatMultiplyExtended
                | K::FloatEqual
                | K::FloatGreater
                | K::FloatGreaterOrEqual
                | K::FloatAbsoluteGreater
                | K::FloatAbsoluteGreaterOrEqual
                | K::FloatReciprocalStep
                | K::FloatReciprocalRootStep
        );
    is_known.then_some(Vector {
        kind,
        size: 2 + word.bits(22, 1) as u8,
        ..plain
    })
}

fn three_same_extra(word: Word, plain: Vector) -> Option<Vector> {
    let signed = !word.bit(29);
    let kind = match (word.bits(11, 4), signed) {
        (0 | 1, false) if matches!(plain.size, 1 | 2) => {
            VectorKind::MultiplyDoublingHighAccumulate {
                subtracts: word.bit(11),
            }
        }
        (2, _) if plain.size == 2 && plain.width != Width::Scalar => {
            VectorKind::DotProduct { signed }
        }
        _ => return None,
    };
    Some(Vector { kind, ..plain })
}

fn three_different(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let signed = !word.bit(29);
    let size = plain.size;
    let kind = match (word.bits(12, 4), signed) {
        (0, _) => K::AddLong { signed },
        (1, _) => K::AddWide { signed },
        (2, _) => K::SubtractLong { signed },
        (3, _) => K::SubtractWide { signed },
        (4, _) => K::AddHigh { rounds: !signed },
        (6, _) => K::SubtractHigh { rounds: !signed },
        (5 | 7, _) => K::DifferenceLong {
            signed,
            accumulates: !word.bit(13),
        },
        (8, _) => K::MultiplyAddLong { signed },
        (10, _) => K::MultiplySubtractLong { signed },
        (12, _) => K::MultiplyLong { signed },
        (9, true) => K::MultiplyDoublingAddLong,
        (11, true) => K::MultiplyDoublingSubtractLong,
        (13, true) => K::MultiplyDoublingLong,
        (14, true) => K::MultiplyPolynomialLong,
        _ => return None,
    };
    let is_doubling = matches!(
        kind,
        K::MultiplyDoublingAddLong | K::MultiplyDoublingSubtractLong | K::MultiplyDoublingLong
    );
    let is_known = match (kind, plain.width) {
        (K::MultiplyPolynomialLong, width) => width != Width::Scalar && matches!(size, 0 | 3),
        (_, Width::Scalar) => is_doubling && matches!(size, 1 | 2),
        _ => size != 3 && (!is_doubling || size != 0),
    };
    is_known.then_some(Vector { kind, ..plain })
}

fn two_misc(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let signed = !word.bit(29);
    let is_scalar = plain.width == Width::Scalar;
    let size = plain.size;
    let code = word.bits(12, 5);
    let is_any = !is_scalar && size != 3;
    let is_whole = !is_scalar || size == 3;
    let (kind, is_known) = match (code, signed) {
        (0, true) => (K::Reverse(3), is_any),
        (0, false) => (K::Reverse(2), !is_scalar && size < 2),
        (1, true) => (K::Reverse(1), !is_scalar && size == 0),
        (2 | 6, _) => (
            K::AddPairsLong {
                signed,
                accumulates: code == 6,
            },
            is_any,
        ),
        (3, _) => (K::AddOtherSign { signed }, true),
        (4, true) => (K::LeadingSigns, is_any),
        (4, false) => (K::LeadingZeros, is_any),
        (5, true) => (K::Count, !is_scalar && size == 0),
        (5, false) if size == 0 => (K::Not, !is_scalar),
        (5, false) => {
            let is_known = !is_scalar && size == 1;
            return is_known.then_some(Vector {
                kind: K::ReverseBits,
                size: 0,
                ..plain
            });
        }
        (7, true) => (K::Absolute { saturates: true }, true),
        (7, false) => (K::Negate { saturates: true }, true),
        (8, true) => (K::GreaterThanZero, is_whole),
        (8, false) => (K::GreaterOrEqualZero, is_whole),
        (9, true) => (K::EqualZero, is_whole),
        (9, false) => (K::LessOrEqualZero, is_whole),
        (10, true) => (K::LessThanZero, is_whole),
        (11, true) => (K::Absolute { saturates: false }, is_whole),
        (11, false) => (K::Negate { saturates: false }, is_whole),
        (18, true) => (K::Narrow, is_any),
        (18, false) => (K::NarrowLosingSign, size != 3),
        (19, false) => (K::ShiftLeftLongBySize, is_any),
        (20, _) => (K::NarrowSaturating { signed }, size != 3),
        _ => return float_misc(word, plain, code),
    };
    is_known.then_some(Vector { kind, ..plain })
}

fn float_misc(word: Word, plain: Vector, code: u32) -> Option<Vector> {
    use VectorKind as K;
    let signed = !word.bit(29);
    let is_scalar = plain.width == Width::Scalar;
    let is_wide = word.bit(22);
    let to_integer = |rounding| K::FloatToInteger { signed, rounding };
    let (kind, in_scalar) = match (code, word.bit(23), signed) {
        (12, true, true) => (K::FloatGreaterThanZero, true),
        (12, true, false) => (K::FloatGreaterOrEqualZero, true),
        (13, true, true) => (K::FloatEqualZero, true),
        (13, true, false) => (K::FloatLessOrEqualZero, true),
        (14, true, true) => (K::FloatLessThanZero, true),
        (15, true, true) => (K::FloatAbsolute, false),
        (15, true, false) => (K::FloatNegate, false),
        (22, false, _) => {
            let is_known = match (signed, is_scalar) {
                (true, false) => true,
                (false, _) => is_wide,
                _ => false,
            };
            return is_known.then_some(Vector {
                kind: K::FloatNarrow { to_odd: !signed },
                size: 1 + u8::from(is_wide),
                ..plain
            });
        }
        (23, false, true) if !is_scalar => {
            return Some(Vector {
                kind: K::FloatWiden,
                size: 1 + u8::from(is_wide),
                ..plain
            });
        }
        (24, false, true) => (K::FloatRound(Rounding::Nearest), false),
        (24, false, false) => (K::FloatRound(Rounding::Away), false),
        (25, false, true) => (K::FloatRound(Rounding::Down), false),
        (25, false, false) | (25, true, false) => (K::FloatRound(Rounding::Current), false),
        (24, true, true) => (K::FloatRound(Rounding::Up), false),
        (25, true, true) => (K::FloatRound(Rounding::TowardZero), false),
        (26, false, _) => (to_integer(Rounding::Nearest), true),
        (27, false, _) => (to_integer(Rounding::Down), true),
        (28, false, _) => (to_integer(Rounding::Away), true),
        (26, true, _) => (to_integer(Rounding::Up), true),
        (27, true, _) => (to_integer(Rounding::TowardZero), true),
        (29, false, _) => (K::IntegerToFloat { signed }, true),
        (28, true, true) if !is_wide => (K::ReciprocalEstimate, false),
        (28, true, false) if !is_wide => (K::ReciprocalRootEstimate, false),
        (29, true, true) => (K::FloatReciprocalEstimate, true),
        (29, true, false) => (K::FloatReciprocalRootEstimate, true),
        (31, true, false) => (K::FloatSquareRoot, false),
        (31, true, true) if is_scalar => (K::FloatReciprocalExponent, true),
        _ => return None,
    };
    (in_scalar || !is_scalar).then_some(Vector {
        kind,
        size: 2 + u8::from(is_wide),
        ..plain
    })
}

fn across(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let signed = !word.bit(29);
    let code = word.bits(12, 5);
    let is_min = word.bit(23);
    let float = 2 + word.bits(22, 1) as u8;
    if plain.width == Width::Scalar {
        let kind = match (code, signed, is_min) {
            (27, true, _) if plain.size == 3 => {
                return Some(Vector {
                    kind: K::AddPairs,
                    ..plain
                });
            }
            (12, false, false) => K::FloatMaxNumberPairs,
            (12, false, true) => K::FloatMinNumberPairs,
            (13, false, false) => K::FloatAddPairs,
            (15, false, false) => K::FloatMaxPairs,
            (15, false, true) => K::FloatMinPairs,
            _ => return None,
        };
        return Some(Vector {
            kind,
            size: float,
            ..plain
        });
    }
    let kind = match (code, signed) {
        (3, _) => K::AddAcrossLong { signed },
        (10, _) => K::MaxAcross { signed },
        (26, _) => K::MinAcross { signed },
        (27, true) => K::AddAcross,
        (12 | 15, false) if float == 2 && plain.width == Width::Full => {
            let kind = match (code, is_min) {
                (12, false) => K::FloatMaxNumberAcross,
                (12, true) => K::FloatMinNumberAcross,
                (_, false) => K::FloatMaxAcross,
                (_, true) => K::FloatMinAcross,
            };
            return Some(Vector {
                kind,
                size: float,
                ..plain
            });
        }
        _ => return None,
    };
    let is_known = plain.size < 2 || plain.size == 2 && plain.width == Width::Full;
    is_known.then_some(Vector { kind, ..plain })
}

fn by_lane(word: Word, plain: Vector) -> Option<Vector> {
    use ByLane as L;
    let signed = !word.bit(29);
    let is_scalar = plain.width == Width::Scalar;
    let code = word.bits(12, 4);
    let is_float = matches!((code, signed), (1 | 5, true) | (9, _));
    let kind = match (code, signed) {
        (0, false) => L::MultiplyAdd,
        (4, false) => L::MultiplySubtract,
        (8, true) => L::Multiply,
        (2, _) => L::MultiplyAddLong { signed },
        (6, _) => L::MultiplySubtractLong { signed },
        (10, _) => L::MultiplyLong { signed },
        (3, true) => L::MultiplyDoublingAddLong,
        (7, true) => L::MultiplyDoublingSubtractLong,
        (11, true) => L::MultiplyDoublingLong,
        (12, true) => L::MultiplyDoublingHigh { rounds: false },
        (13, true) => L::MultiplyDoublingHigh { rounds: true },
        (13 | 15, false) => L::MultiplyDoublingHighAccumulate {
            subtracts: code == 15,
        },
        (14, _) if plain.size == 2 && !is_scalar => L::DotProduct { signed },
        (1, true) => L::FloatMultiplyAdd,
        (5, true) => L::FloatMultiplySubtract,
        (9, true) => L::FloatMultiply,
        (9, false) => L::FloatMultiplyExtended,
        _ => return None,
    };
    let (h, l, m) = (word.bits(11, 1), word.bits(21, 1), word.bits(20, 1));
    let (size, index, rm) = match plain.size {
        1 if !is_float => (1, h << 2 | l << 1 | m, word.bits(16, 4) as u8),
        2 => (2, h << 1 | l, word.rm()),
        3 if is_float && l == 0 => (3, h, word.rm()),
        _ => return None,
    };
    let in_scalar = is_float
        || matches!(
            kind,
            L::MultiplyDoublingAddLong
                | L::MultiplyDoublingSubtractLong
                | L::MultiplyDoublingLong
                | L::MultiplyDoublingHigh { .. }
                | L::MultiplyDoublingHighAccumulate { .. }
        );
    (in_scalar || !is_scalar).then_some(Vector {
        kind: VectorKind::ByLane(kind),
        size,
        rm,
        number: index.into(),
        ..plain
    })
}

fn shift(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let signed = !word.bit(29);
    let is_scalar = plain.width == Width::Scalar;
    let whole = word.bits(16, 7);
    let size = 31 - (whole >> 3).leading_zeros();
    let len = 8 << size;
    let code = word.bits(11, 5);
    let is_whole = !is_scalar || size == 3;
    let is_narrow = size != 3;
    let (right, left) = (2 * len - whole, whole - len);
    let (kind, number, is_known) = match (code, signed) {
        (0 | 2 | 4 | 6, _) => {
            let kind = K::ShiftRight {
                signed,
                rounds: code & 4 != 0,
                accumulates: code & 2 != 0,
            };
            (kind, right, is_whole)
        }
        (8, false) => (K::ShiftRightInserting, right, is_whole),
        (10, true) => (K::ShiftLeft, left, is_whole),
        (10, false) => (K::ShiftLeftInserting, left, is_whole),
        (12, false) => (K::ShiftLeftLosingSign, left, true),
        (14, _) => (K::ShiftLeftSaturating { signed }, left, true),
        (16 | 17, true) => {
            let kind = K::ShiftRightNarrow { rounds: code == 17 };
            (kind, right, is_narrow && !is_scalar)
        }
        (16 | 17, false) => {
            let kind = K::ShiftRightNarrowLosingSign { rounds: code == 17 };
            (kind, right, is_narrow)
        }
        (18 | 19, _) => {
            let kind = K::ShiftRightNarrowSaturating {
                signed,
                rounds: code == 19,
            };
            (kind, right, is_narrow)
        }
        (20, _) => (K::ShiftLeftLong { signed }, left, is_narrow && !is_scalar),
        (28, _) => (K::FixedToFloat { signed }, right, size >= 2),
        (31, _) => (K::FloatToFixed { signed }, right, size >= 2),
        _ => return None,
    };
    is_known.then_some(Vector {
        kind,
        size: size as u8,
        number: number.into(),
        ..plain
    })
}

fn constant(word: Word, plain: Vector) -> Option<Vector> {
    let inverts = word.bit(29);
    let mode = word.bits(12, 4);
    let bits = u64::from(word.bits(16, 3) << 5 | word.bits(5, 5));
    if word.bit(11) {
        return None;
    }
    let fours = |value: u64| value | value << 32;
    let shifted = fours(bits << ((mode >> 1 & 3) * 8));
    let pairs = (bits << ((mode >> 1 & 1) * 8)).wrapping_mul(0x0001_0001_0001_0001);
    let (value, joins) = match mode {
        0b0000..=0b0111 => (shifted, mode & 1 != 0),
        0b1000..=0b1011 => (pairs, mode & 1 != 0),
        0b1100 => (fours(bits << 8 | 0xff), false),
        0b1101 => (fours(bits << 16 | 0xffff), false),
        0b1110 if inverts => {
            let lanes = (0..8).filter(|at| bits >> at & 1 != 0);
            let value = lanes.fold(0, |value, at| value | 0xff << (at * 8));
            return Some(Vector {
                kind: VectorKind::Constant,
                number: value,
                ..plain
            });
        }
        0b1110 => (bits.wrapping_mul(0x0101_0101_0101_0101), false),
        _ => {
            let value = match inverts {
                false => fours(expand(FloatSize::Single, bits as u32)),
                true if plain.width == Width::Full => expand(FloatSize::Double, bits as u32),
                true => return None,
            };
            return Some(Vector {
                kind: VectorKind::Constant,
                number: value,
                ..plain
            });
        }
    };
    let (kind, number) = match (joins, inverts) {
        (true, false) => (VectorKind::ConstantOr, value),
        (true, true) => (VectorKind::ConstantAndNot, value),
        (false, false) => (VectorKind::Constant, value),
        (false, true) => (VectorKind::Constant, !value),
    };
    Some(Vector {
        kind,
        number,
        ..plain
    })
}

fn copy(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let place = word.bits(16, 5);
    if plain.size != 0 || place & 15 == 0 {
        return None;
    }
    let size = place.trailing_zeros();
    let index = u64::from(place >> (size + 1));
    let code = word.bits(11, 4);
    let full = plain.width == Width::Full;
    let (kind, number) = match (word.bit(29), code) {
        (true, code) if full => (K::InsertLane, index | u64::from(code >> size) << 32),
        (false, 0) => (K::CopyLane, index),
        _ if plain.width == Width::Scalar => return None,
        (false, 1) => (K::CopyGeneral, 0),
        (false, 3) if full => (K::InsertGeneral, index),
        (false, 5) if size < 2 || size == 2 && full => (K::MoveToGeneral { signed: true }, index),
        (false, 7) if full == (size == 3) => (K::MoveToGeneral { signed: false }, index),
        _ => return None,
    };
    Some(Vector {
        kind,
        size: size as u8,
        number,
        ..plain
    })
}

fn permute(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    let kind = match word.bits(12, 3) {
        1 => K::UnzipEven,
        2 => K::TransposeEven,
        3 => K::ZipLow,
        5 => K::UnzipOdd,
        6 => K::TransposeOdd,
        7 => K::ZipHigh,
        _ => return None,
    };
    Some(Vector { kind, ..plain })
}

fn digest(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    if plain.size != 0 || word.bit(29) {
        return None;
    }
    let kind = match (plain.width, word.bits(12, 5)) {
        (Width::Full, 4) => K::AesEncrypt,
        (Width::Full, 5) => K::AesDecrypt,
        (Width::Full, 6) => K::AesMixColumns,
        (Width::Full, 7) => K::AesInverseMixColumns,
        (Width::Scalar, 0) => K::Sha1Hash,
        (Width::Scalar, 1) => K::Sha1Schedule1,
        (Width::Scalar, 2) => K::Sha256Schedule0,
        _ => return None,
    };
    Some(Vector { kind, ..plain })
}

fn digest_three(word: Word, plain: Vector) -> Option<Vector> {
    use VectorKind as K;
    if plain.size != 0 || word.bit(29) || word.bit(11) {
        return None;
    }
    let kind = match word.bits(12, 3) {
        0 => K::Sha1Choose,
        1 => K::Sha1Parity,
        2 => K::Sha1Majority,
        3 => K::Sha1Schedule0,
        4 => K::Sha256Hash,
        5 => K::Sha256Hash2,
        6 => K::Sha256Schedule1,
        _ => return None,
    };
    Some(Vector { kind, ..plain })
}
