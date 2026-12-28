use crate::decode_vector;
use crate::op::{
    After, Atomic, Binary, BitField, Condition, Extend, LoadExtend, Logic, MoveWide, Op, Operand,
    Place, Shift, ShiftKind, Unary,
};

const BREAKPOINT: u32 = 1;
const HALT: u32 = 2;

/// The bits of an instruction.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Word(pub(crate) u32);

impl Word {
    /// `len` bits, the lowest of which is number `from`.
    pub(crate) const fn bits(self, from: u32, len: u32) -> u32 {
        self.0 >> from & ((1 << len) - 1)
    }

    pub(crate) const fn bit(self, at: u32) -> bool {
        self.0 >> at & 1 != 0
    }

    /// The same as a number that may be negative.
    pub(crate) const fn signed(self, from: u32, len: u32) -> i64 {
        let shift = 64 - len;
        ((self.bits(from, len) as i64) << shift) >> shift
    }

    pub(crate) const fn rd(self) -> u8 {
        self.bits(0, 5) as u8
    }

    pub(crate) const fn rn(self) -> u8 {
        self.bits(5, 5) as u8
    }

    pub(crate) const fn ra(self) -> u8 {
        self.bits(10, 5) as u8
    }

    pub(crate) const fn rm(self) -> u8 {
        self.bits(16, 5) as u8
    }

    pub(crate) const fn condition(self, from: u32) -> Condition {
        Condition::from_bits(self.bits(from, 4))
    }
}

/// Tells what an instruction does.
#[must_use]
pub fn decode(word: u32) -> Op {
    let word = Word(word);
    let op = match word.bits(25, 4) {
        0b1000 | 0b1001 => constants(word),
        0b1010 | 0b1011 => branches(word),
        0b0100 | 0b0110 | 0b1100 | 0b1110 => memory(word),
        0b0101 | 0b1101 => registers(word),
        0b0111 | 0b1111 => decode_vector::decode(word),
        _ => None,
    };
    op.unwrap_or(Op::Undefined)
}

/// The constant logic instructions name by thirteen bits.
fn bit_mask(is_wide: bool, n: u32, rotation: u32, ones: u32) -> Option<u64> {
    let len = 31 - (n << 6 | !ones & 0x3f).leading_zeros().min(31);
    if len == 0 || !is_wide && n != 0 {
        return None;
    }
    let size = 1 << len;
    let levels = size - 1;
    let ones = ones & levels;
    let rotation = rotation & levels;
    if ones == levels {
        return None;
    }
    let element = (1_u64 << (ones + 1)) - 1;
    let whole = u64::MAX >> (64 - size);
    let turned = match rotation {
        0 => element,
        by => (element >> by | element << (size - by)) & whole,
    };
    let mask = (0..64 / size).fold(0, |mask, index| mask | turned << (index * size));
    Some(if is_wide { mask } else { mask & 0xffff_ffff })
}

const fn logic(bits: u32) -> Logic {
    match bits {
        0 => Logic::And,
        1 => Logic::Or,
        2 => Logic::Xor,
        _ => Logic::AndSettingFlags,
    }
}

const fn shift(bits: u32, amount: u32) -> Shift {
    let kind = match bits {
        0 => ShiftKind::Left,
        1 => ShiftKind::Right,
        2 => ShiftKind::Arithmetic,
        _ => ShiftKind::Rotate,
    };
    Shift {
        kind,
        amount: amount as u8,
    }
}

const fn extend(bits: u32) -> Extend {
    Extend {
        size: (bits & 3) as u8,
        is_signed: bits & 4 != 0,
    }
}

fn constants(word: Word) -> Option<Op> {
    let wide = word.bit(31);
    let (rd, rn) = (word.rd(), word.rn());
    Some(match word.bits(23, 3) {
        0b000 | 0b001 => {
            let offset = word.signed(5, 19) << 2 | i64::from(word.bits(29, 2));
            let is_page = word.bit(31);
            Op::Address {
                rd,
                is_page,
                offset: if is_page { offset << 12 } else { offset },
            }
        }
        0b010 => Op::AddConstant {
            wide,
            subtracts: word.bit(30),
            sets_flags: word.bit(29),
            rd,
            rn,
            value: u64::from(word.bits(10, 12)) << if word.bit(22) { 12 } else { 0 },
        },
        0b100 => Op::LogicConstant {
            wide,
            logic: logic(word.bits(29, 2)),
            rd,
            rn,
            value: bit_mask(wide, word.bits(22, 1), word.bits(16, 6), word.bits(10, 6))?,
        },
        0b101 => {
            let shift = word.bits(21, 2) as u8 * 16;
            let kind = match word.bits(29, 2) {
                0 => MoveWide::Inverted,
                2 => MoveWide::Zeroing,
                3 => MoveWide::Keeping,
                _ => return None,
            };
            if !wide && shift > 16 {
                return None;
            }
            Op::MoveWide {
                wide,
                kind,
                rd,
                value: word.bits(5, 16) as u16,
                shift,
            }
        }
        0b110 => {
            let kind = match word.bits(29, 2) {
                0 => BitField::Signed,
                1 => BitField::Inserting,
                2 => BitField::Unsigned,
                _ => return None,
            };
            let (rotation, last) = (word.bits(16, 6) as u8, word.bits(10, 6) as u8);
            if word.bit(22) != wide || !wide && (rotation > 31 || last > 31) {
                return None;
            }
            Op::BitField {
                wide,
                kind,
                rd,
                rn,
                rotation,
                last,
            }
        }
        0b111 => {
            let from = word.bits(10, 6) as u8;
            let is_known = word.bits(29, 2) == 0 && !word.bit(21) && word.bit(22) == wide;
            if !is_known || !wide && from > 31 {
                return None;
            }
            Op::Extract {
                wide,
                rd,
                rn,
                rm: word.rm(),
                from,
            }
        }
        _ => return None,
    })
}

fn branches(word: Word) -> Option<Op> {
    let rt = word.rd();
    Some(match word.bits(29, 3) {
        0b000 | 0b100 => Op::Branch {
            links: word.bit(31),
            offset: word.signed(0, 26) << 2,
        },
        0b001 | 0b101 => match word.bit(25) {
            false => Op::CompareAndBranch {
                wide: word.bit(31),
                if_zero: !word.bit(24),
                rt,
                offset: word.signed(5, 19) << 2,
            },
            true => Op::TestAndBranch {
                bit: (word.bits(31, 1) << 5 | word.bits(19, 5)) as u8,
                if_zero: !word.bit(24),
                rt,
                offset: word.signed(5, 14) << 2,
            },
        },
        0b010 if word.bits(24, 2) == 0 && !word.bit(4) => Op::BranchIf {
            condition: word.condition(0),
            offset: word.signed(5, 19) << 2,
        },
        0b110 => match word.bits(24, 2) {
            0b00 => exceptions(word)?,
            0b01 if word.bits(22, 2) == 0 => system(word)?,
            0b10 | 0b11 => branches_to(word)?,
            _ => return None,
        },
        _ => return None,
    })
}

fn exceptions(word: Word) -> Option<Op> {
    let number = word.bits(5, 16) as u16;
    match (word.bits(21, 3), word.bits(0, 5)) {
        (0, 1) => Some(Op::Supervisor),
        (BREAKPOINT, 0) => Some(Op::Break(number)),
        (HALT, 0) => Some(Op::Halt(number)),
        _ => None,
    }
}

fn system(word: Word) -> Option<Op> {
    let rt = word.rd();
    let register = word.bits(5, 16) as u16;
    let (op1, crn, crm, op2) = (
        word.bits(16, 3),
        word.bits(12, 4),
        word.bits(8, 4),
        word.bits(5, 3),
    );
    Some(match (word.bit(21), word.bits(19, 2)) {
        (true, 2 | 3) => Op::ReadSystem { rt, register },
        (false, 2 | 3) => Op::WriteSystem { rt, register },
        (false, 0) => match crn {
            2 | 4 => Op::Nothing,
            3 if op2 == 2 => Op::ClearExclusive,
            3 => Op::Barrier,
            _ => return None,
        },
        (false, 1) if op1 == 3 && crn == 7 => match (crm, op2) {
            (4, 1) => Op::ZeroBlock { rt },
            (5, 1) => Op::InvalidateInstructions { rt },
            (10..=14, 1) => Op::Nothing,
            _ => return None,
        },
        _ => return None,
    })
}

fn branches_to(word: Word) -> Option<Op> {
    let (kind, how) = (word.bits(21, 4), word.bits(10, 6));
    if word.bits(16, 5) != 31 {
        return None;
    }
    let is_checked = matches!(how, 2 | 3);
    if how != 0 && !is_checked {
        return None;
    }
    let rn = word.rn();
    let to = |links, returns| Op::BranchTo { rn, links, returns };
    Some(match kind {
        0 => to(false, false),
        1 => to(true, false),
        2 if is_checked => Op::BranchTo {
            rn: 30,
            links: false,
            returns: true,
        },
        2 => to(false, true),
        8 if is_checked => to(false, false),
        9 if is_checked => to(true, false),
        _ => return None,
    })
}

fn registers(word: Word) -> Option<Op> {
    let wide = word.bit(31);
    let (rd, rn, rm) = (word.rd(), word.rn(), word.rm());
    let amount = word.bits(10, 6);
    let is_amount = wide || amount < 32;
    let (subtracts, sets_flags) = (word.bit(30), word.bit(29));
    Some(match word.bits(24, 5) {
        0b01010 if is_amount => Op::Logic {
            wide,
            logic: logic(word.bits(29, 2)),
            inverts: word.bit(21),
            rd,
            rn,
            rm,
            shift: shift(word.bits(22, 2), amount),
        },
        0b01011 if !word.bit(21) => {
            if !is_amount || word.bits(22, 2) == 3 {
                return None;
            }
            Op::Add {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                rm,
                shift: shift(word.bits(22, 2), amount),
            }
        }
        0b01011 => {
            let shift = word.bits(10, 3) as u8;
            if shift > 4 || word.bits(22, 2) != 0 {
                return None;
            }
            Op::AddExtended {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                rm,
                extend: extend(word.bits(13, 3)),
                shift,
            }
        }
        0b11010 => match word.bits(21, 3) {
            0 if amount == 0 => Op::AddCarry {
                wide,
                subtracts,
                sets_flags,
                rd,
                rn,
                rm,
            },
            2 if sets_flags && !word.bit(10) && !word.bit(4) => Op::CompareIf {
                wide,
                subtracts,
                rn,
                with: match word.bit(11) {
                    true => Operand::Constant(rm),
                    false => Operand::Register(rm),
                },
                condition: word.condition(12),
                otherwise: word.bits(0, 4) as u8,
            },
            4 if !sets_flags && !word.bit(11) => Op::Select {
                wide,
                rd,
                rn,
                rm,
                condition: word.condition(12),
                inverts: word.bit(30),
                increments: word.bit(10),
            },
            6 if !sets_flags && word.bit(30) => unary(word)?,
            6 if !sets_flags => binary(word)?,
            _ => return None,
        },
        0b11011 if word.bits(29, 2) == 0 => multiply(word)?,
        _ => return None,
    })
}

fn unary(word: Word) -> Option<Op> {
    let wide = word.bit(31);
    if word.rm() == 1 {
        return Some(Op::Nothing);
    }
    if word.rm() != 0 {
        return None;
    }
    let kind = match word.bits(10, 6) {
        0 => Unary::ReverseBits,
        1 => Unary::ReverseBytes(1),
        2 => Unary::ReverseBytes(2),
        3 if wide => Unary::ReverseBytes(3),
        4 => Unary::LeadingZeros,
        5 => Unary::LeadingSigns,
        _ => return None,
    };
    Some(Op::Unary {
        wide,
        kind,
        rd: word.rd(),
        rn: word.rn(),
    })
}

fn binary(word: Word) -> Option<Op> {
    let wide = word.bit(31);
    let (rd, rn, rm) = (word.rd(), word.rn(), word.rm());
    let code = word.bits(10, 6);
    let kind = match code {
        2 => Binary::DivideUnsigned,
        3 => Binary::DivideSigned,
        8 => Binary::ShiftLeft,
        9 => Binary::ShiftRight,
        10 => Binary::ShiftArithmetic,
        11 => Binary::Rotate,
        0b01_0000..=0b01_0111 => {
            let size = (code & 3) as u8;
            if (size == 3) != wide {
                return None;
            }
            return Some(Op::Crc {
                size,
                is_castagnoli: code & 4 != 0,
                rd,
                rn,
                rm,
            });
        }
        _ => return None,
    };
    Some(Op::Binary {
        wide,
        kind,
        rd,
        rn,
        rm,
    })
}

fn multiply(word: Word) -> Option<Op> {
    let wide = word.bit(31);
    let (rd, rn, rm, ra) = (word.rd(), word.rn(), word.rm(), word.ra());
    let subtracts = word.bit(15);
    let is_signed = !word.bit(23);
    Some(match word.bits(21, 3) {
        0 => Op::MultiplyAdd {
            wide,
            subtracts,
            rd,
            rn,
            rm,
            ra,
        },
        1 | 5 if wide => Op::MultiplyAddLong {
            is_signed,
            subtracts,
            rd,
            rn,
            rm,
            ra,
        },
        2 | 6 if wide && !subtracts => Op::MultiplyHigh {
            is_signed,
            rd,
            rn,
            rm,
        },
        _ => return None,
    })
}

fn memory(word: Word) -> Option<Op> {
    match (word.bits(27, 3), word.bit(26), word.bits(24, 2)) {
        (0b001, false, 0) => exclusive(word),
        (0b001 | 0b101, true, 0 | 1) if !word.bit(31) && !word.bit(29) => structures(word),
        (0b011 | 0b111, _, 0) if word.bits(27, 2) == 0b11 && !word.bit(29) => literal(word),
        (0b011, false, 1) if !word.bit(21) && word.bits(10, 2) == 0 => ordered(word),
        (0b101, _, 0 | 1) => pairs(word),
        (0b111, _, 0 | 1) => single(word),
        _ => None,
    }
}

fn exclusive(word: Word) -> Option<Op> {
    let size = word.bits(30, 2) as u8;
    let (rs, rt, rt2, rn) = (word.rm(), word.rd(), word.ra(), word.rn());
    let loads = word.bit(22);
    let place = Place::Offset { rn, offset: 0 };
    Some(match (word.bit(23), word.bit(21)) {
        (false, false) if loads => Op::LoadExclusive {
            size,
            rt,
            rt2: None,
            rn,
        },
        (false, false) => Op::StoreExclusive {
            size,
            rs,
            rt,
            rt2: None,
            rn,
        },
        (false, true) if size >= 2 && loads => Op::LoadExclusive {
            size,
            rt,
            rt2: Some(rt2),
            rn,
        },
        (false, true) if size >= 2 => Op::StoreExclusive {
            size,
            rs,
            rt,
            rt2: Some(rt2),
            rn,
        },
        (false, true) if rt2 == 31 && rs % 2 == 0 && rt % 2 == 0 => Op::CompareAndSwapPair {
            size: size + 2,
            rs,
            rt,
            rn,
        },
        (true, false) if loads => Op::Load {
            size,
            extend: LoadExtend::Zero,
            rt,
            place,
        },
        (true, false) => Op::StoreRelease { size, rt, place },
        (true, true) if rt2 == 31 => Op::CompareAndSwap { size, rs, rt, rn },
        _ => return None,
    })
}

/// Loads and stores that keep their order, with an offset.
fn ordered(word: Word) -> Option<Op> {
    let size = word.bits(30, 2) as u8;
    let rt = word.rd();
    let place = Place::Offset {
        rn: word.rn(),
        offset: word.signed(12, 9),
    };
    Some(match word.bits(22, 2) {
        0 => Op::StoreRelease { size, rt, place },
        kind => Op::Load {
            size,
            extend: load_extend(size, kind)?,
            rt,
            place,
        },
    })
}

fn load_extend(size: u8, kind: u32) -> Option<LoadExtend> {
    match (kind, size) {
        (1, _) => Some(LoadExtend::Zero),
        (2, 0..=2) => Some(LoadExtend::SignToWhole),
        (3, 0..=1) => Some(LoadExtend::SignToWord),
        _ => None,
    }
}

fn literal(word: Word) -> Option<Op> {
    let kind = word.bits(30, 2) as u8;
    let (rt, offset) = (word.rd(), word.signed(5, 19) << 2);
    if word.bit(26) {
        return (kind < 3).then_some(Op::LoadVectorLiteral {
            size: kind + 2,
            rt,
            offset,
        });
    }
    Some(match kind {
        3 => Op::Nothing,
        kind => Op::LoadLiteral {
            size: if kind == 1 { 3 } else { 2 },
            is_signed: kind == 2,
            rt,
            offset,
        },
    })
}

fn pairs(word: Word) -> Option<Op> {
    let kind = word.bits(30, 2) as u8;
    let is_vector = word.bit(26);
    let (size, is_signed) = match (is_vector, kind) {
        (true, 0..=2) => (kind + 2, false),
        (false, 0) => (2, false),
        (false, 1) if word.bit(22) && word.bits(23, 2) != 0 => (2, true),
        (false, 2) => (3, false),
        _ => return None,
    };
    let (rt, rt2, rn) = (word.rd(), word.ra(), word.rn());
    let offset = word.signed(15, 7) << size;
    let place = match word.bits(23, 2) {
        0 | 2 => Place::Offset { rn, offset },
        1 => Place::After { rn, offset },
        _ => Place::Before { rn, offset },
    };
    Some(match (is_vector, word.bit(22)) {
        (true, true) => Op::LoadVectorPair {
            size,
            rt,
            rt2,
            place,
        },
        (true, false) => Op::StoreVectorPair {
            size,
            rt,
            rt2,
            place,
        },
        (false, true) => Op::LoadPair {
            size,
            is_signed,
            rt,
            rt2,
            place,
        },
        (false, false) => Op::StorePair {
            size,
            rt,
            rt2,
            place,
        },
    })
}

fn single(word: Word) -> Option<Op> {
    let is_vector = word.bit(26);
    let kind = word.bits(22, 2);
    let size = match is_vector {
        true => (word.bits(23, 1) << 2 | word.bits(30, 2)) as u8,
        false => word.bits(30, 2) as u8,
    };
    if size > 4 {
        return None;
    }
    let is_hint = !is_vector && size == 3 && kind == 2;
    let (rt, rn) = (word.rd(), word.rn());
    let place = if word.bit(24) {
        Place::Offset {
            rn,
            offset: i64::from(word.bits(10, 12)) << size,
        }
    } else if word.bit(21) {
        match word.bits(10, 2) {
            0 if !is_vector => return atomic(word),
            2 if word.bit(14) => Place::Indexed {
                rn,
                rm: word.rm(),
                extend: extend(word.bits(13, 3)),
                shift: if word.bit(12) { size } else { 0 },
            },
            _ => return None,
        }
    } else {
        let offset = word.signed(12, 9);
        match word.bits(10, 2) {
            0 => Place::Offset { rn, offset },
            1 => Place::After { rn, offset },
            2 if !is_vector && !is_hint => Place::Offset { rn, offset },
            3 => Place::Before { rn, offset },
            _ => return None,
        }
    };
    if is_hint {
        let is_moving = matches!(place, Place::After { .. } | Place::Before { .. });
        return (!is_moving).then_some(Op::Nothing);
    }
    Some(match (is_vector, kind) {
        (true, 1 | 3) => Op::LoadVector { size, rt, place },
        (true, _) => Op::StoreVector { size, rt, place },
        (false, 0) => Op::Store { size, rt, place },
        (false, kind) => Op::Load {
            size,
            extend: load_extend(size, kind)?,
            rt,
            place,
        },
    })
}

fn atomic(word: Word) -> Option<Op> {
    let size = word.bits(30, 2) as u8;
    let (rs, rt, rn) = (word.rm(), word.rd(), word.rn());
    let kind = match (word.bit(15), word.bits(12, 3)) {
        (false, 0) => Atomic::Add,
        (false, 1) => Atomic::Clear,
        (false, 2) => Atomic::Xor,
        (false, 3) => Atomic::Set,
        (false, 4) => Atomic::MaxSigned,
        (false, 5) => Atomic::MinSigned,
        (false, 6) => Atomic::MaxUnsigned,
        (false, 7) => Atomic::MinUnsigned,
        (true, 0) => Atomic::Swap,
        (true, 4) if rs == 31 => {
            return Some(Op::Load {
                size,
                extend: LoadExtend::Zero,
                rt,
                place: Place::Offset { rn, offset: 0 },
            });
        }
        _ => return None,
    };
    Some(Op::Atomic {
        size,
        kind,
        rs,
        rt,
        rn,
    })
}

fn structures(word: Word) -> Option<Op> {
    let full = word.bit(30);
    let loads = word.bit(22);
    let (rt, rn, rm) = (word.rd(), word.rn(), word.rm());
    let moves = word.bit(23);
    if !moves && rm != 0 {
        return None;
    }
    let after = |len: usize| match (moves, rm) {
        (false, _) => After::Stays,
        (true, 31) => After::Moves(len as u8),
        (true, rm) => After::MovesBy(rm),
    };
    let size = word.bits(10, 2) as u8;
    if !word.bit(24) {
        if word.bit(21) {
            return None;
        }
        let (repeats, parts) = match word.bits(12, 4) {
            0b0000 => (1, 4),
            0b0010 => (4, 1),
            0b0100 => (1, 3),
            0b0110 => (3, 1),
            0b0111 => (1, 1),
            0b1000 => (1, 2),
            0b1010 => (2, 1),
            _ => return None,
        };
        if size == 3 && !full && parts != 1 {
            return None;
        }
        let len = usize::from(repeats * parts) * if full { 16 } else { 8 };
        return Some(Op::Structures {
            loads,
            full,
            size,
            repeats,
            parts,
            rt,
            rn,
            after: after(len),
        });
    }
    let parts = (word.bits(13, 1) << 1 | word.bits(21, 1)) as u8 + 1;
    let whole = u8::from(full) << 3 | word.bits(12, 1) as u8 * 4 | size;
    let (size, index) = match (word.bits(14, 2), size) {
        (0, _) => (0, whole),
        (1, 0 | 2) => (1, whole >> 1),
        (2, 0) => (2, whole >> 2),
        (2, 1) if !word.bit(12) => (3, whole >> 3),
        (3, size) if loads && !word.bit(12) => {
            return Some(Op::Replicate {
                full,
                size,
                parts,
                rt,
                rn,
                after: after(usize::from(parts) << size),
            });
        }
        _ => return None,
    };
    Some(Op::Lane {
        loads,
        size,
        index,
        parts,
        rt,
        rn,
        after: after(usize::from(parts) << size),
    })
}
