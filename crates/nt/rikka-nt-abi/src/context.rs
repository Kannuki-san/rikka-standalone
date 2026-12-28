/// Which parts of a [`Context`] are meant.
pub mod context_flags {
    pub const AMD64: u32 = 0x0010_0000;
    pub const CONTROL: u32 = AMD64 | 0x01;
    pub const INTEGER: u32 = AMD64 | 0x02;
    pub const SEGMENTS: u32 = AMD64 | 0x04;
    pub const FLOATING_POINT: u32 = AMD64 | 0x08;
    pub const DEBUG_REGISTERS: u32 = AMD64 | 0x10;
    pub const XSTATE: u32 = AMD64 | 0x40;
    pub const FULL: u32 = CONTROL | INTEGER | FLOATING_POINT;
    pub const ALL: u32 = FULL | SEGMENTS | DEBUG_REGISTERS;
}

/// `XSAVE_FORMAT`: the x87 and SSE registers as `fxsave` writes them.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(16))]
pub struct FloatingState {
    pub control: u16,
    pub status: u16,
    pub tag: u8,
    pub reserved: u8,
    pub opcode: u16,
    pub error_offset: u32,
    pub error_selector: u32,
    pub data_offset: u32,
    pub data_selector: u32,
    pub mxcsr: u32,
    pub mxcsr_mask: u32,
    pub x87: [[u64; 2]; 8],
    pub xmm: [[u64; 2]; 16],
    pub unused: [[u64; 2]; 6],
}

impl FloatingState {
    /// The state a thread starts with.
    pub const INITIAL: Self = Self {
        control: 0x027f,
        status: 0,
        tag: 0,
        reserved: 0,
        opcode: 0,
        error_offset: 0,
        error_selector: 0,
        data_offset: 0,
        data_selector: 0,
        mxcsr: 0x1f80,
        mxcsr_mask: 0,
        x87: [[0; 2]; 8],
        xmm: [[0; 2]; 16],
        unused: [[0; 2]; 6],
    };

    /// `FLOATING_SAVE_AREA`: the x87 registers as `fnsave` writes them.
    pub fn to_saved(&self) -> [u32; 28] {
        const LAST_WORD: usize = 27;
        let mut saved = [0; 28];
        saved[0] = self.control.into();
        saved[1] = self.status.into();
        saved[2] = self.whole_tag().into();
        saved[3] = self.error_offset;
        saved[4] = self.error_selector & 0xffff | u32::from(self.opcode) << 16;
        saved[5] = self.data_offset;
        saved[6] = self.data_selector;
        let mut area = [0; 80];
        for (bytes, register) in area.as_chunks_mut::<10>().0.iter_mut().zip(&self.x87) {
            bytes[..8].copy_from_slice(&register[0].to_le_bytes());
            bytes[8..].copy_from_slice(&register[1].to_le_bytes()[..2]);
        }
        for (word, bytes) in saved[7..LAST_WORD].iter_mut().zip(area.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        saved
    }

    /// Takes over the x87 registers from what [`FloatingState::to_saved`]
    /// makes.
    pub fn load_saved(&mut self, saved: &[u32; 28]) {
        const EMPTY: u32 = 3;
        self.control = saved[0] as u16;
        self.status = saved[1] as u16;
        self.tag = (0..8).fold(0, |tag, index| {
            let is_used = saved[2] >> (2 * index) & 3 != EMPTY;
            tag | u8::from(is_used) << index
        });
        self.error_offset = saved[3];
        self.error_selector = saved[4] & 0xffff;
        self.opcode = (saved[4] >> 16) as u16;
        self.data_offset = saved[5];
        self.data_selector = saved[6];
        let mut area = [0; 80];
        for (bytes, word) in area.as_chunks_mut::<4>().0.iter_mut().zip(&saved[7..27]) {
            *bytes = word.to_le_bytes();
        }
        for (register, bytes) in self.x87.iter_mut().zip(area.as_chunks::<10>().0) {
            let mut high = [0; 8];
            high[..2].copy_from_slice(&bytes[8..]);
            let low = bytes[..8].try_into().map_or(0, u64::from_le_bytes);
            *register = [low, u64::from_le_bytes(high)];
        }
    }

    fn whole_tag(&self) -> u16 {
        const VALID: u16 = 0;
        const ZERO: u16 = 1;
        const SPECIAL: u16 = 2;
        const EMPTY: u16 = 3;
        const EXPONENT: u64 = 0x7fff;
        let top = usize::from(self.status >> 11 & 7);
        (0..8).fold(0, |tag, index| {
            let [mantissa, high] = self.x87[(index + 8 - top) % 8];
            let kind = match (mantissa, high & EXPONENT) {
                _ if self.tag >> index & 1 == 0 => EMPTY,
                (0, 0) => ZERO,
                (_, 0 | EXPONENT) => SPECIAL,
                (mantissa, _) if mantissa >> 63 == 0 => SPECIAL,
                _ => VALID,
            };
            tag | kind << (2 * index)
        })
    }
}

/// `CONTEXT`: the registers of a thread.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(16))]
pub struct Context {
    pub home: [u64; 6],
    pub flags: u32,
    pub mxcsr: u32,
    pub cs: u16,
    pub ds: u16,
    pub es: u16,
    pub fs: u16,
    pub gs: u16,
    pub ss: u16,
    pub eflags: u32,
    pub debug: [u64; 6],
    pub rax: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rbx: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub floating: FloatingState,
    pub vector: [[u64; 2]; 26],
    pub vector_control: u64,
    pub debug_control: u64,
    pub last_branch_to: u64,
    pub last_branch_from: u64,
    pub last_exception_to: u64,
    pub last_exception_from: u64,
}

impl Context {
    pub const CODE_SELECTOR: u16 = 0x33;
    /// The selector of code of 32 bits.
    pub const NARROW_CODE_SELECTOR: u16 = 0x23;
    pub const DATA_SELECTOR: u16 = 0x2b;
    pub const TEB_SELECTOR: u16 = 0x53;
    pub const INITIAL_EFLAGS: u32 = 0x200;

    /// The flag that makes the processor stop after every instruction.
    pub const TRAP_FLAG: u32 = 0x100;

    /// The registers of a thread about to start at `rip` on the stack at `rsp`.
    pub fn starting_at(rip: u64, rsp: u64) -> Self {
        Self {
            home: [0; 6],
            flags: context_flags::FULL,
            mxcsr: FloatingState::INITIAL.mxcsr,
            cs: Self::CODE_SELECTOR,
            ds: Self::DATA_SELECTOR,
            es: Self::DATA_SELECTOR,
            fs: Self::TEB_SELECTOR,
            gs: Self::DATA_SELECTOR,
            ss: Self::DATA_SELECTOR,
            eflags: Self::INITIAL_EFLAGS,
            debug: [0; 6],
            rax: 0,
            rcx: 0,
            rdx: 0,
            rbx: 0,
            rsp,
            rbp: 0,
            rsi: 0,
            rdi: 0,
            r8: 0,
            r9: 0,
            r10: 0,
            r11: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            rip,
            floating: FloatingState::INITIAL,
            vector: [[0; 2]; 26],
            vector_control: 0,
            debug_control: 0,
            last_branch_to: 0,
            last_branch_from: 0,
            last_exception_to: 0,
            last_exception_from: 0,
        }
    }
}

/// `EXCEPTION_RECORD`: what went wrong and where.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ExceptionRecord {
    pub code: u32,
    pub flags: u32,
    pub next: u64,
    pub address: u64,
    pub parameter_count: u32,
    pub padding: u32,
    pub parameters: [u64; 15],
}

const _: () = {
    assert!(size_of::<Context>() == 0x4d0);
    assert!(core::mem::offset_of!(Context, rax) == 0x78);
    assert!(core::mem::offset_of!(Context, rip) == 0xf8);
    assert!(core::mem::offset_of!(Context, floating) == 0x100);
    assert!(core::mem::offset_of!(Context, vector) == 0x300);
    assert!(size_of::<ExceptionRecord>() == 0x98);
};
