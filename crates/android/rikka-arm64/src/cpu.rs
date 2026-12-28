/// The registers of an ARM64 processor, laid out for translated code.
#[repr(C, align(64))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cpu {
    /// The whole numbers, the last of which is the stack pointer.
    pub x: [u64; 32],
    /// The vectors, which hold floating-point numbers in their lowest bits.
    pub v: [u128; 32],
    pub pc: u64,
    pub flags: Flags,
    pub fpcr: u32,
    pub fpsr: u32,
    /// The thread register programs keep the address of their own data in.
    pub thread: u64,
    pub exclusive: Exclusive,
}

/// What the last exclusive load has seen, for the store that follows it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exclusive {
    pub address: u64,
    pub low: u64,
    pub high: u64,
}

impl Exclusive {
    /// An address no load has.
    pub(crate) const NOWHERE: u64 = u64::MAX;
}

/// What comparisons find, each as zero or one.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub negative: u8,
    pub zero: u8,
    pub carry: u8,
    pub overflow: u8,
}

impl Flags {
    #[must_use]
    pub const fn new(negative: bool, zero: bool, carry: bool, overflow: bool) -> Self {
        Self {
            negative: negative as u8,
            zero: zero as u8,
            carry: carry as u8,
            overflow: overflow as u8,
        }
    }

    /// From the four bits instructions have them in.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self::new(bits & 8 != 0, bits & 4 != 0, bits & 2 != 0, bits & 1 != 0)
    }

    #[must_use]
    pub const fn bits(self) -> u8 {
        self.negative << 3 | self.zero << 2 | self.carry << 1 | self.overflow
    }
}

/// The saturation bit of the status register.
pub(crate) const SATURATED: u32 = 1 << 27;

impl Cpu {
    pub const STACK: usize = 31;

    #[must_use]
    pub fn new() -> Self {
        Self {
            x: [0; 32],
            v: [0; 32],
            pc: 0,
            flags: Flags::default(),
            fpcr: 0,
            fpsr: 0,
            thread: 0,
            exclusive: Exclusive {
                address: Exclusive::NOWHERE,
                low: 0,
                high: 0,
            },
        }
    }

    /// A register where the last number reads as zero.
    pub(crate) fn get(&self, register: u8) -> u64 {
        match register {
            31 => 0,
            register => self.x[usize::from(register)],
        }
    }

    /// Sets a register, unless it is the one that is always zero.
    pub(crate) fn set(&mut self, register: u8, value: u64) {
        if register != 31 {
            self.x[usize::from(register)] = value;
        }
    }

    pub(crate) fn get_or_stack(&self, register: u8) -> u64 {
        self.x[usize::from(register)]
    }

    pub(crate) fn set_or_stack(&mut self, register: u8, value: u64) {
        self.x[usize::from(register)] = value;
    }
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}
