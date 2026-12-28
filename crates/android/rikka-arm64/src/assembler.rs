/// A register for whole numbers of the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Gpr {
    Rax,
    Rcx,
    Rdx,
    Rbx,
    Rsp,
    Rbp,
    Rsi,
    Rdi,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
}

/// A vector register of the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Xmm(pub(crate) u8);

/// What an instruction of the host works on in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mem {
    pub(crate) base: Gpr,
    /// Another register, and the power of two it is multiplied by.
    pub(crate) index: Option<(Gpr, u8)>,
    pub(crate) offset: i32,
}

impl Mem {
    pub(crate) const fn at(base: Gpr, offset: i32) -> Self {
        Self {
            base,
            index: None,
            offset,
        }
    }
}

/// The second operand of an instruction.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Rm {
    Register(u8),
    Memory(Mem),
}

impl From<Gpr> for Rm {
    fn from(register: Gpr) -> Self {
        Self::Register(register as u8)
    }
}

impl From<Xmm> for Rm {
    fn from(register: Xmm) -> Self {
        Self::Register(register.0)
    }
}

impl From<Mem> for Rm {
    fn from(memory: Mem) -> Self {
        Self::Memory(memory)
    }
}

/// The two-operand instructions of whole numbers, by their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Alu {
    Add = 0,
    Or = 1,
    AddCarry = 2,
    SubtractBorrow = 3,
    And = 4,
    Subtract = 5,
    Xor = 6,
    Compare = 7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ShiftBy {
    RotateLeft = 0,
    RotateRight = 1,
    Left = 4,
    Right = 5,
    Arithmetic = 7,
}

/// The conditions of the host, by their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Cc {
    Overflow = 0,
    NoOverflow = 1,
    Below = 2,
    NotBelow = 3,
    Equal = 4,
    NotEqual = 5,
    NotAbove = 6,
    Above = 7,
    Sign = 8,
    NoSign = 9,
    Parity = 10,
    NoParity = 11,
    Less = 12,
    NotLess = 13,
    NotGreater = 14,
    Greater = 15,
}

impl Cc {
    pub(crate) const fn inverted(self) -> Self {
        const ALL: [Cc; 16] = [
            Cc::NoOverflow,
            Cc::Overflow,
            Cc::NotBelow,
            Cc::Below,
            Cc::NotEqual,
            Cc::Equal,
            Cc::Above,
            Cc::NotAbove,
            Cc::NoSign,
            Cc::Sign,
            Cc::NoParity,
            Cc::Parity,
            Cc::NotLess,
            Cc::Less,
            Cc::Greater,
            Cc::NotGreater,
        ];
        ALL[self as usize]
    }
}

/// The table an instruction is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Map {
    M0F = 1,
    M0F38 = 2,
    M0F3A = 3,
}

/// What stands before instructions of vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Prefix {
    None = 0,
    P66 = 1,
    F3 = 2,
    F2 = 3,
}

/// One instruction of vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Avx {
    pub(crate) prefix: Prefix,
    pub(crate) map: Map,
    pub(crate) wide: bool,
    pub(crate) code: u8,
}

impl Avx {
    pub(crate) const fn new(prefix: Prefix, map: Map, code: u8) -> Self {
        Self {
            prefix,
            map,
            wide: false,
            code,
        }
    }

    pub(crate) const fn wide(mut self) -> Self {
        self.wide = true;
        self
    }
}

/// A place in code that is jumped to before or after it is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Label(usize);

#[derive(Clone, Copy, Debug)]
struct Fixup {
    at: usize,
    label: Label,
}

/// Code of the host as it is written.
#[derive(Debug, Default)]
pub(crate) struct Assembler {
    pub(crate) code: Vec<u8>,
    labels: Vec<Option<usize>>,
    fixups: Vec<Fixup>,
}

impl Assembler {
    pub(crate) fn len(&self) -> usize {
        self.code.len()
    }

    pub(crate) fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    /// Says that a place is here.
    pub(crate) fn bind(&mut self, label: Label) {
        self.labels[label.0] = Some(self.code.len());
    }

    /// Fills in all jumps to places inside.
    pub(crate) fn finish(&mut self) {
        for Fixup { at, label } in std::mem::take(&mut self.fixups) {
            if let Some(target) = self.labels[label.0] {
                let by = target as i64 - (at as i64 + 4);
                self.code[at..at + 4].copy_from_slice(&(by as i32).to_le_bytes());
            }
        }
    }

    pub(crate) fn byte(&mut self, byte: u8) {
        self.code.push(byte);
    }

    pub(crate) fn int(&mut self, value: i32) {
        self.code.extend(value.to_le_bytes());
    }

    pub(crate) fn long(&mut self, value: u64) {
        self.code.extend(value.to_le_bytes());
    }

    /// Fills up until the next byte is at a multiple of `to`, and `by` more.
    pub(crate) fn align(&mut self, to: usize, by: usize) {
        while (self.code.len() + by) % to != 0 {
            self.byte(0x90);
        }
    }

    fn operand(&mut self, register: u8, rm: Rm) {
        let register = register & 7;
        match rm {
            Rm::Register(rm) => self.byte(0xc0 | register << 3 | rm & 7),
            Rm::Memory(Mem {
                base,
                index,
                offset,
            }) => {
                let base = base as u8;
                let short = i8::try_from(offset);
                let mode = match short {
                    Ok(0) if base & 7 != 5 => 0,
                    Ok(_) => 1,
                    Err(_) => 2,
                };
                if index.is_some() || base & 7 == 4 {
                    let (index, scale) =
                        index.map_or((4, 0), |(index, scale)| (index as u8, scale));
                    self.byte(mode << 6 | register << 3 | 4);
                    self.byte(scale << 6 | (index & 7) << 3 | base & 7);
                } else {
                    self.byte(mode << 6 | register << 3 | base & 7);
                }
                match (mode, short) {
                    (1, Ok(offset)) => self.byte(offset as u8),
                    (2, _) => self.int(offset),
                    _ => {}
                }
            }
        }
    }

    fn high_bits(rm: Rm) -> (u8, u8) {
        match rm {
            Rm::Register(rm) => (0, rm >> 3),
            Rm::Memory(memory) => {
                let index = memory.index.map_or(0, |(index, _)| index as u8 >> 3);
                (index, memory.base as u8 >> 3)
            }
        }
    }

    /// An instruction with a register and an operand. `forces` asks for the
    /// prefix that makes low bytes of all registers reachable.
    fn encode(&mut self, wide: bool, forces: bool, code: &[u8], register: u8, rm: Rm) {
        let (index, base) = Self::high_bits(rm);
        let rex = u8::from(wide) << 3 | (register >> 3) << 2 | index << 1 | base;
        let (prefixes, code) = match code {
            [prefix @ (0x66 | 0xf2 | 0xf3), rest @ ..] => (Some(*prefix), rest),
            code => (None, code),
        };
        if let Some(prefix) = prefixes {
            self.byte(prefix);
        }
        if rex != 0 || forces {
            self.byte(0x40 | rex);
        }
        self.code.extend(code);
        self.operand(register, rm);
    }

    pub(crate) fn alu(&mut self, wide: bool, kind: Alu, to: Gpr, from: impl Into<Rm>) {
        self.encode(wide, false, &[kind as u8 * 8 + 3], to as u8, from.into());
    }

    pub(crate) fn alu_constant(&mut self, wide: bool, kind: Alu, to: impl Into<Rm>, value: i32) {
        match i8::try_from(value) {
            Ok(value) => {
                self.encode(wide, false, &[0x83], kind as u8, to.into());
                self.byte(value as u8);
            }
            Err(_) => {
                self.encode(wide, false, &[0x81], kind as u8, to.into());
                self.int(value);
            }
        }
    }

    pub(crate) fn test(&mut self, wide: bool, one: Gpr, other: Gpr) {
        self.encode(wide, false, &[0x85], other as u8, one.into());
    }

    pub(crate) fn test_constant(&mut self, wide: bool, one: impl Into<Rm>, value: i32) {
        self.encode(wide, false, &[0xf7], 0, one.into());
        self.int(value);
    }

    pub(crate) fn mov(&mut self, wide: bool, to: Gpr, from: impl Into<Rm>) {
        self.encode(wide, false, &[0x8b], to as u8, from.into());
    }

    pub(crate) fn mov_constant(&mut self, to: Gpr, value: u64) {
        let low = to as u8 & 7;
        let high = to as u8 >> 3;
        if let Ok(value) = u32::try_from(value) {
            if high != 0 {
                self.byte(0x41);
            }
            self.byte(0xb8 | low);
            self.int(value as i32);
        } else if let Ok(value) = i32::try_from(value as i64) {
            self.encode(true, false, &[0xc7], 0, to.into());
            self.int(value);
        } else {
            self.byte(0x48 | high);
            self.byte(0xb8 | low);
            self.long(value);
        }
    }

    pub(crate) fn lea(&mut self, wide: bool, to: Gpr, from: Mem) {
        self.encode(wide, false, &[0x8d], to as u8, from.into());
    }

    /// Loads a whole number, and fills the rest of the register.
    pub(crate) fn load(&mut self, size: u8, sign: Option<bool>, to: Gpr, from: impl Into<Rm>) {
        let from = from.into();
        let (wide, code): (bool, &[u8]) = match (size, sign) {
            (0, None) => (false, &[0x0f, 0xb6]),
            (1, None) => (false, &[0x0f, 0xb7]),
            (0, Some(wide)) => (wide, &[0x0f, 0xbe]),
            (1, Some(wide)) => (wide, &[0x0f, 0xbf]),
            (2, None) => (false, &[0x8b]),
            (2, Some(_)) => (true, &[0x63]),
            _ => (true, &[0x8b]),
        };
        self.encode(wide, size == 0, code, to as u8, from);
    }

    pub(crate) fn store(&mut self, size: u8, to: Mem, from: Gpr) {
        let (wide, code): (bool, &[u8]) = match size {
            0 => (false, &[0x88]),
            1 => (false, &[0x66, 0x89]),
            2 => (false, &[0x89]),
            _ => (true, &[0x89]),
        };
        self.encode(wide, size == 0, code, from as u8, to.into());
    }

    /// Writes zero, or another small constant.
    pub(crate) fn store_constant(&mut self, size: u8, to: Mem, value: i32) {
        let (wide, code): (bool, &[u8]) = match size {
            0 => (false, &[0xc6]),
            1 => (false, &[0x66, 0xc7]),
            2 => (false, &[0xc7]),
            _ => (true, &[0xc7]),
        };
        self.encode(wide, false, code, 0, to.into());
        match size {
            0 => self.byte(value as u8),
            1 => self.code.extend((value as i16).to_le_bytes()),
            _ => self.int(value),
        }
    }

    pub(crate) fn shift(&mut self, wide: bool, kind: ShiftBy, to: Gpr, by: u8) {
        if by != 0 {
            self.encode(wide, false, &[0xc1], kind as u8, to.into());
            self.byte(by);
        }
    }

    /// Shifts by the lowest bits of `rcx`.
    pub(crate) fn shift_by_rcx(&mut self, wide: bool, kind: ShiftBy, to: Gpr) {
        self.encode(wide, false, &[0xd3], kind as u8, to.into());
    }

    /// `to = high:low >> by`, where `to` holds the low half.
    pub(crate) fn shift_double(&mut self, wide: bool, to: Gpr, high: Gpr, by: u8) {
        self.encode(wide, false, &[0x0f, 0xac], high as u8, to.into());
        self.byte(by);
    }

    pub(crate) fn not(&mut self, wide: bool, to: Gpr) {
        self.encode(wide, false, &[0xf7], 2, to.into());
    }

    pub(crate) fn negate(&mut self, wide: bool, to: Gpr) {
        self.encode(wide, false, &[0xf7], 3, to.into());
    }

    /// Multiplies `rax`, with the upper half of the product in `rdx`.
    pub(crate) fn multiply_wide(&mut self, is_signed: bool, by: Gpr) {
        self.encode(
            true,
            false,
            &[0xf7],
            if is_signed { 5 } else { 4 },
            by.into(),
        );
    }

    /// Divides `rdx:rax`.
    pub(crate) fn divide(&mut self, wide: bool, is_signed: bool, by: Gpr) {
        self.encode(
            wide,
            false,
            &[0xf7],
            if is_signed { 7 } else { 6 },
            by.into(),
        );
    }

    /// Fills `rdx` with the sign of `rax`.
    pub(crate) fn spread_sign(&mut self, wide: bool) {
        if wide {
            self.byte(0x48);
        }
        self.byte(0x99);
    }

    pub(crate) fn multiply(&mut self, wide: bool, to: Gpr, by: impl Into<Rm>) {
        self.encode(wide, false, &[0x0f, 0xaf], to as u8, by.into());
    }

    pub(crate) fn swap_bytes(&mut self, wide: bool, to: Gpr) {
        let to = to as u8;
        let rex = u8::from(wide) << 3 | to >> 3;
        if rex != 0 {
            self.byte(0x40 | rex);
        }
        self.byte(0x0f);
        self.byte(0xc8 | to & 7);
    }

    pub(crate) fn leading_zeros(&mut self, wide: bool, to: Gpr, from: Gpr) {
        self.encode(wide, false, &[0xf3, 0x0f, 0xbd], to as u8, from.into());
    }

    pub(crate) fn set(&mut self, condition: Cc, to: impl Into<Rm>) {
        self.encode(false, true, &[0x0f, 0x90 | condition as u8], 0, to.into());
    }

    pub(crate) fn move_if(&mut self, wide: bool, condition: Cc, to: Gpr, from: impl Into<Rm>) {
        let code = [0x0f, 0x40 | condition as u8];
        self.encode(wide, false, &code, to as u8, from.into());
    }

    /// Sets the carry to a bit of a register.
    pub(crate) fn test_bit(&mut self, wide: bool, of: Gpr, bit: u8) {
        self.encode(wide, false, &[0x0f, 0xba], 4, of.into());
        self.byte(bit);
    }

    /// Two-operand instructions on a byte in memory and a low byte.
    pub(crate) fn alu_byte_to(&mut self, kind: Alu, to: Mem, from: Gpr) {
        self.encode(false, true, &[kind as u8 * 8], from as u8, to.into());
    }

    /// The same from memory to a low byte.
    pub(crate) fn alu_byte_from(&mut self, kind: Alu, to: Gpr, from: Mem) {
        self.encode(false, true, &[kind as u8 * 8 + 2], to as u8, from.into());
    }

    pub(crate) fn compare_byte(&mut self, one: Mem, value: u8) {
        self.encode(false, false, &[0x80], Alu::Compare as u8, one.into());
        self.byte(value);
    }

    pub(crate) fn compare_byte_with(&mut self, one: Gpr, other: Mem) {
        self.encode(false, true, &[0x3a], one as u8, other.into());
    }

    /// `lock` and an instruction that swaps with memory.
    pub(crate) fn exchange_add(&mut self, size: u8, with: Mem, value: Gpr) {
        self.locked(size, 0xc0, with, value);
    }

    pub(crate) fn compare_exchange(&mut self, size: u8, with: Mem, value: Gpr) {
        self.locked(size, 0xb0, with, value);
    }

    fn locked(&mut self, size: u8, code: u8, with: Mem, value: Gpr) {
        self.byte(0xf0);
        match size {
            0 => self.encode(false, true, &[0x0f, code], value as u8, with.into()),
            1 => self.encode(
                false,
                false,
                &[0x66, 0x0f, code | 1],
                value as u8,
                with.into(),
            ),
            size => self.encode(
                size == 3,
                false,
                &[0x0f, code | 1],
                value as u8,
                with.into(),
            ),
        }
    }

    pub(crate) fn exchange(&mut self, size: u8, with: Mem, value: Gpr) {
        match size {
            0 => self.encode(false, true, &[0x86], value as u8, with.into()),
            1 => self.encode(false, false, &[0x66, 0x87], value as u8, with.into()),
            size => self.encode(size == 3, false, &[0x87], value as u8, with.into()),
        }
    }

    pub(crate) fn fence(&mut self) {
        self.code.extend([0x0f, 0xae, 0xf0]);
    }

    pub(crate) fn jump(&mut self, to: Label) {
        self.byte(0xe9);
        self.fix(to);
    }

    pub(crate) fn jump_if(&mut self, condition: Cc, to: Label) {
        self.byte(0x0f);
        self.byte(0x80 | condition as u8);
        self.fix(to);
    }

    fn fix(&mut self, label: Label) {
        self.fixups.push(Fixup {
            at: self.code.len(),
            label,
        });
        self.int(0);
    }

    pub(crate) fn jump_to(&mut self, to: impl Into<Rm>) {
        self.encode(false, false, &[0xff], 4, to.into());
    }

    pub(crate) fn call(&mut self, to: Gpr) {
        self.encode(false, false, &[0xff], 2, to.into());
    }

    /// `op to, first, second`, where unused first operands are 0.
    pub(crate) fn avx(&mut self, op: Avx, to: u8, first: u8, second: impl Into<Rm>) {
        let second = second.into();
        let (index, base) = Self::high_bits(second);
        let inverted = |bit: u8| (bit ^ 1) & 1;
        let tail = u8::from(op.wide) << 7 | (!first & 15) << 3 | op.prefix as u8;
        if index == 0 && base == 0 && !op.wide && op.map == Map::M0F {
            self.byte(0xc5);
            self.byte(inverted(to >> 3) << 7 | tail & 0x7f);
        } else {
            self.byte(0xc4);
            let high = inverted(to >> 3) << 7 | inverted(index) << 6 | inverted(base) << 5;
            self.byte(high | op.map as u8);
            self.byte(tail);
        }
        self.byte(op.code);
        self.operand(to, second);
    }

    pub(crate) fn avx_constant(
        &mut self,
        op: Avx,
        to: u8,
        first: u8,
        second: impl Into<Rm>,
        value: u8,
    ) {
        self.avx(op, to, first, second);
        self.byte(value);
    }
}
