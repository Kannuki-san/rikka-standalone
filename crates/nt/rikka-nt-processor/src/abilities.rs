use crate::bits::bits;
use crate::leaves::{Flag, Leaves, Maker, Registers, flag};

/// What Linux tells of running other systems on the processor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Virtualization {
    /// Whether the firmware leaves it on.
    pub is_on: bool,
    /// Whether the processor translates the addresses of other systems itself.
    pub translates_addresses: bool,
}

impl Virtualization {
    /// Reads it from the text of `/proc/cpuinfo`.
    #[must_use]
    pub fn read(information: &str) -> Self {
        let has = |wanted: &[&str]| {
            information
                .lines()
                .filter_map(|line| line.split_once(':'))
                .filter(|(name, _)| matches!(name.trim(), "flags" | "vmx flags"))
                .flat_map(|(_, flags)| flags.split_whitespace())
                .any(|flag| wanted.contains(&flag))
        };
        let is_on = has(&["vmx", "svm"]);
        Self {
            is_on,
            translates_addresses: is_on && has(&["ept", "npt"]),
        }
    }
}

/// How Linux has set up the processors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Way {
    /// The parts of the registers it keeps for every thread, as `xgetbv` tells
    /// them.
    pub kept_registers: u64,
    /// Whether programs may read and write the bases of segments.
    pub opens_segment_bases: bool,
    /// Whether what `rdtscp` and `rdpid` tell is the number of the processor
    /// for programs, with nothing above it.
    pub tells_numbers: bool,
    pub virtualization: Virtualization,
}

/// How programs read the counter of the processor in order with what is around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterReading {
    /// By `rdtscp`.
    Numbered,
    /// By `rdtsc` behind `lfence`.
    Fenced,
}

impl CounterReading {
    /// The bit that asks for it in `QpcBypassEnabled` of the shared page.
    #[must_use]
    pub fn bypass(self) -> u8 {
        match self {
            Self::Numbered => 0x80,
            Self::Fenced => 0x20,
        }
    }
}

/// What programs may use of the processors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Abilities {
    shared: u64,
    kernel: u64,
    /// How to read the counter.
    pub counter: CounterReading,
}

const VECTORS: u64 = 0x6;
const LONG_VECTORS: u64 = 0xe6;

impl Abilities {
    /// Finds out what the processors can do and Linux lets programs do.
    pub fn find<A: Fn(u32, u32) -> Registers>(leaves: &Leaves<A>, way: Way) -> Self {
        let has = |flag: Flag| leaves.has(flag);
        let keeps = |parts: u64| way.kept_registers & parts == parts;
        let has_xsave = has(flag::XSAVE) && has(flag::XSAVE_IS_ON);
        let has_avx = has_xsave && keeps(VECTORS) && has(flag::AVX);
        let has_numbered_counter = has(flag::NUMBERED_TIME_STAMP);
        let is_open = way.opens_segment_bases;
        let Virtualization {
            is_on,
            translates_addresses,
        } = way.virtualization;
        let shared = bits(&[
            (2, has(flag::EXCHANGE_8)),
            (3, has(flag::MMX)),
            (6, has(flag::SSE)),
            (7, has(flag::THREE_D_NOW)),
            (8, has(flag::TIME_STAMP)),
            (9, has(flag::PHYSICAL_EXTENSION)),
            (10, has(flag::SSE2)),
            (12, has(flag::NO_EXECUTE)),
            (13, has(flag::SSE3)),
            (14, has(flag::EXCHANGE_16)),
            (17, has_xsave),
            (20, translates_addresses),
            (21, is_on),
            (22, is_open),
            (23, true),
            (28, has(flag::RANDOM)),
            (32, has_numbered_counter && way.tells_numbers),
            (33, has(flag::PROCESSOR_NUMBER) && way.tells_numbers),
            (35, has(flag::MONITORS)),
            (36, has(flag::SSSE3)),
            (37, has(flag::SSE4_1)),
            (38, has(flag::SSE4_2)),
            (39, has_avx),
            (40, has_avx && has(flag::AVX2)),
            (41, has_avx && keeps(LONG_VECTORS) && has(flag::AVX512)),
            (42, has(flag::FAST_STRINGS)),
            (60, has(flag::BMI2)),
            (61, has(flag::MOVES_64_BYTES)),
        ]);
        const OF_ALL_WITH_64_BITS: u64 = 0x0001_3dfe;
        let maker = leaves.maker();
        let kernel = OF_ALL_WITH_64_BITS
            | bits(&[
                (0, has(flag::GUARDS_EXECUTION)),
                (14, has(flag::THREE_D_NOW)),
                (15, has_xsave && has(flag::XSAVEOPT)),
                (19, has(flag::SSE3)),
                (21, maker == Maker::Amd),
                (23, has_xsave),
                (24, maker == Maker::Intel),
                (26, translates_addresses),
                (27, is_on),
                (28, is_open),
                (29, has(flag::NO_EXECUTE)),
                (31, has(flag::NO_EXECUTE)),
                (32, has(flag::RANDOM)),
                (33, has(flag::GUARDS_ACCESS)),
                (34, has_numbered_counter),
                (37, has(flag::HUGE_PAGES)),
                (38, has_xsave && has(flag::XSAVES)),
                (47, has(flag::SSSE3)),
                (48, has(flag::SSE4_1)),
                (49, has(flag::SSE4_2)),
            ]);
        Self {
            shared,
            kernel,
            counter: if has_numbered_counter {
                CounterReading::Numbered
            } else {
                CounterReading::Fenced
            },
        }
    }

    /// The numbers `IsProcessorFeaturePresent` knows them by, which are their
    /// places in `ProcessorFeatures` of the shared page.
    pub fn shared(&self) -> impl Iterator<Item = usize> + use<> {
        let shared = self.shared;
        (0..u64::BITS as usize).filter(move |number| shared & 1 << number != 0)
    }

    /// The feature bits as the kernel keeps them.
    #[must_use]
    pub fn kernel(&self) -> u64 {
        self.kernel
    }
}
