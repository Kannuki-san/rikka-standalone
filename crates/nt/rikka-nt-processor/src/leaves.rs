/// What `cpuid` leaves in the registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    pub eax: u32,
    pub ebx: u32,
    pub ecx: u32,
    pub edx: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Register {
    Eax,
    Ebx,
    Ecx,
    Edx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Maker {
    Intel,
    Amd,
    Other,
}

/// One bit of what `cpuid` tells.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Flag {
    leaf: u32,
    part: u32,
    register: Register,
    bit: u32,
}

const BASIC: u32 = 0;
const EXTENDED: u32 = 0x8000_0000;

impl Flag {
    const fn basic(register: Register, bit: u32) -> Self {
        Self::of(1, register, bit)
    }

    const fn structured(register: Register, bit: u32) -> Self {
        Self::of(7, register, bit)
    }

    const fn extended(register: Register, bit: u32) -> Self {
        Self::of(EXTENDED + 1, register, bit)
    }

    const fn guarding(bit: u32) -> Self {
        Self::of(EXTENDED + 8, Register::Ebx, bit)
    }

    const fn of(leaf: u32, register: Register, bit: u32) -> Self {
        Self {
            leaf,
            part: 0,
            register,
            bit,
        }
    }
}

pub(crate) mod flag {
    use super::Flag;
    use super::Register::{Eax, Ebx, Ecx, Edx};

    pub(crate) const TIME_STAMP: Flag = Flag::basic(Edx, 4);
    pub(crate) const PHYSICAL_EXTENSION: Flag = Flag::basic(Edx, 6);
    pub(crate) const EXCHANGE_8: Flag = Flag::basic(Edx, 8);
    pub(crate) const MMX: Flag = Flag::basic(Edx, 23);
    pub(crate) const SSE: Flag = Flag::basic(Edx, 25);
    pub(crate) const SSE2: Flag = Flag::basic(Edx, 26);
    pub(crate) const SSE3: Flag = Flag::basic(Ecx, 0);
    pub(crate) const SSSE3: Flag = Flag::basic(Ecx, 9);
    pub(crate) const EXCHANGE_16: Flag = Flag::basic(Ecx, 13);
    pub(crate) const CONTEXT_IDENTIFIERS: Flag = Flag::basic(Ecx, 17);
    pub(crate) const SSE4_1: Flag = Flag::basic(Ecx, 19);
    pub(crate) const SSE4_2: Flag = Flag::basic(Ecx, 20);
    pub(crate) const XSAVE: Flag = Flag::basic(Ecx, 26);
    pub(crate) const XSAVE_IS_ON: Flag = Flag::basic(Ecx, 27);
    pub(crate) const AVX: Flag = Flag::basic(Ecx, 28);
    pub(crate) const RANDOM: Flag = Flag::basic(Ecx, 30);

    pub(crate) const AVX2: Flag = Flag::structured(Ebx, 5);
    pub(crate) const GUARDS_EXECUTION: Flag = Flag::structured(Ebx, 7);
    pub(crate) const BMI2: Flag = Flag::structured(Ebx, 8);
    pub(crate) const FAST_STRINGS: Flag = Flag::structured(Ebx, 9);
    pub(crate) const FORGETS_BY_CONTEXT: Flag = Flag::structured(Ebx, 10);
    pub(crate) const AVX512: Flag = Flag::structured(Ebx, 16);
    pub(crate) const GUARDS_ACCESS: Flag = Flag::structured(Ebx, 20);
    pub(crate) const PROCESSOR_NUMBER: Flag = Flag::structured(Ecx, 22);
    pub(crate) const MOVES_64_BYTES: Flag = Flag::structured(Ecx, 28);
    pub(crate) const SPECULATION_BARRIERS: Flag = Flag::structured(Edx, 26);
    pub(crate) const THREAD_BARRIERS: Flag = Flag::structured(Edx, 27);
    pub(crate) const FLUSHES_CACHE: Flag = Flag::structured(Edx, 28);
    pub(crate) const STORE_BYPASS: Flag = Flag::structured(Edx, 31);

    pub(crate) const XSAVEOPT: Flag = Flag {
        part: 1,
        ..Flag::of(0xd, Eax, 0)
    };
    pub(crate) const XSAVES: Flag = Flag {
        part: 1,
        ..Flag::of(0xd, Eax, 3)
    };

    pub(crate) const NO_EXECUTE: Flag = Flag::extended(Edx, 20);
    pub(crate) const HUGE_PAGES: Flag = Flag::extended(Edx, 26);
    pub(crate) const NUMBERED_TIME_STAMP: Flag = Flag::extended(Edx, 27);
    pub(crate) const THREE_D_NOW: Flag = Flag::extended(Edx, 31);
    pub(crate) const MONITORS: Flag = Flag::extended(Ecx, 29);

    pub(crate) const AMD_PREDICTION_BARRIER: Flag = Flag::guarding(12);
    pub(crate) const AMD_SPECULATION_BARRIERS: Flag = Flag::guarding(14);
    pub(crate) const AMD_THREAD_BARRIERS: Flag = Flag::guarding(15);
    pub(crate) const AMD_STORE_BYPASS: Flag = Flag::guarding(24);
}

/// What a processor tells of itself.
#[derive(Clone, Copy, Debug)]
pub struct Leaves<A> {
    ask: A,
    highest: [u32; 2],
}

impl<A: Fn(u32, u32) -> Registers> Leaves<A> {
    /// Reads them through `cpuid`, which is asked by leaf and part of it.
    pub fn new(ask: A) -> Self {
        let highest = [BASIC, EXTENDED].map(|first| ask(first, 0).eax);
        Self { ask, highest }
    }

    pub(crate) fn has(&self, flag: Flag) -> bool {
        let highest = self.highest[usize::from(flag.leaf >= EXTENDED)];
        if flag.leaf > highest {
            return false;
        }
        let told = (self.ask)(flag.leaf, flag.part);
        let register = match flag.register {
            Register::Eax => told.eax,
            Register::Ebx => told.ebx,
            Register::Ecx => told.ecx,
            Register::Edx => told.edx,
        };
        register & 1 << flag.bit != 0
    }

    pub(crate) fn maker(&self) -> Maker {
        let Registers { ebx, ecx, edx, .. } = (self.ask)(BASIC, 0);
        let name = [ebx, edx, ecx].map(u32::to_le_bytes);
        match name.as_flattened() {
            b"GenuineIntel" => Maker::Intel,
            b"AuthenticAMD" => Maker::Amd,
            _ => Maker::Other,
        }
    }
}
