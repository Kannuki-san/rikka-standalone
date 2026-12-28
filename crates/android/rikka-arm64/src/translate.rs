use std::ops::Range;

use crate::assembler::{Alu, Assembler, Avx, Cc, Gpr, Label, Map, Mem, Prefix, ShiftBy, Xmm};
use crate::context::{CACHE_LEN, Reason, place};
use crate::cpu::{Cpu, Flags};
use crate::op::{Condition, Extend, Op, Place, Register};
use crate::registers::{Bank, Held, Valid, WHOLE};
use crate::trace::{self, Step, Trace, needs_flags, reads_flags, sets_flags, side_target, uses};

/// The registers of the host that stand for ones of the program.
pub(crate) const HOSTS: [Gpr; 11] = [
    Gpr::Rbx,
    Gpr::R12,
    Gpr::R13,
    Gpr::R14,
    Gpr::R15,
    Gpr::Rsi,
    Gpr::Rdi,
    Gpr::R8,
    Gpr::R9,
    Gpr::R10,
    Gpr::R11,
];
/// How many of these a function of the host leaves alone.
const KEPT_BY_CALLS: usize = 5;
const VECTORS: usize = 13;
/// Vector registers for steps in between.
pub(crate) const T0: Xmm = Xmm(13);
pub(crate) const T1: Xmm = Xmm(14);
pub(crate) const T2: Xmm = Xmm(15);
const STATE: Gpr = Gpr::Rbp;
const STACK: Register = 31;
/// The program's register calls leave their way back in.
const LINK: Register = 30;
const LEN: u64 = 4;

pub(crate) const MOVE_ALIGNED: Avx = Avx::new(Prefix::None, Map::M0F, 0x28);
pub(crate) const STORE_ALIGNED: Avx = Avx::new(Prefix::None, Map::M0F, 0x29);
/// Moves the lowest 64 bits, and clears the others.
pub(crate) const MOVE_LOW: Avx = Avx::new(Prefix::F3, Map::M0F, 0x7e);
pub(crate) const INSERT_SINGLE: Avx = Avx::new(Prefix::P66, Map::M0F3A, 0x21);
const KEEP_LOWEST: u8 = 0b1110;
const SHIFT_BYTES: Avx = Avx::new(Prefix::P66, Map::M0F, 0x73);
const BYTES_UP: u8 = 7;
const BYTES_DOWN: u8 = 3;

/// Where the flags of the program are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlagsIn {
    Memory,
    /// Nobody needs them any more.
    Nowhere,
    /// In those of the host, as a subtraction leaves them.
    Subtraction,
    /// The same, as an addition does.
    Addition,
    /// The same, as a comparison of numbers with a point does.
    Comparison,
}

impl FlagsIn {
    /// The flags of the program, if those of the host stand for them.
    fn of_host(self, flags: u64) -> Option<Flags> {
        let bit = |at: u32| flags >> at & 1 != 0;
        let (carry, parity, zero, sign, overflow) = (bit(0), bit(2), bit(6), bit(7), bit(11));
        match self {
            Self::Memory | Self::Nowhere => None,
            Self::Subtraction => Some(Flags::new(sign, zero, !carry, overflow)),
            Self::Addition => Some(Flags::new(sign, zero, carry, overflow)),
            Self::Comparison => Some(Flags::new(
                carry && !parity,
                zero && !parity,
                !carry || parity,
                parity,
            )),
        }
    }
}

/// A base an instruction moves before it uses memory, and by how much.
fn moved_before(op: &Op) -> Option<(Register, i64)> {
    match op {
        Op::Load { place, .. }
        | Op::Store { place, .. }
        | Op::LoadPair { place, .. }
        | Op::StorePair { place, .. }
        | Op::LoadVector { place, .. }
        | Op::StoreVector { place, .. }
        | Op::LoadVectorPair { place, .. }
        | Op::StoreVectorPair { place, .. } => match place {
            Place::Before { rn, offset } => Some((*rn, *offset)),
            _ => None,
        },
        _ => None,
    }
}

/// What the host tests for a condition of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Test {
    Always,
    Never,
    If(Cc),
    /// Also not if the numbers could not be compared.
    IfOrdered(Cc),
    /// Also if they could not.
    IfUnordered(Cc),
}

/// What stands for what at one place.
#[derive(Clone, Debug)]
struct Picture {
    general: Bank,
    vector: Bank,
    flags: FlagsIn,
}

/// Code beside the way the program mostly takes.
enum Aside {
    /// Leaves for another address.
    Exit {
        label: Label,
        picture: Picture,
        target: u64,
    },
    /// Leaves with the same instruction next.
    Interrupt {
        label: Label,
        picture: Picture,
        address: u64,
    },
    /// Has an instruction done by the interpreter, and goes on.
    Assist {
        label: Label,
        back: Label,
        picture: Picture,
        step: Step,
    },
}

/// What the instructions at an address have become.
pub(crate) struct Translation {
    pub(crate) code: Vec<u8>,
    /// Where all the instructions were read.
    pub(crate) spans: Box<[Range<u64>]>,
}

struct Loop {
    label: Label,
    picture: Picture,
}

/// Translates instructions that follow each other.
pub(crate) struct Translator<'a> {
    pub(crate) asm: Assembler,
    /// Where the code will lie.
    origin: u64,
    is_code: &'a dyn Fn(u64) -> bool,
    trace: Trace,
    needs_flags_after: Vec<bool>,
    general: Bank,
    vector: Bank,
    pub(crate) flags: FlagsIn,
    asides: Vec<Aside>,
    loops: Vec<Option<Loop>>,
    /// The instruction being translated.
    pub(crate) index: usize,
    /// What stood for what along the way, if somebody wants to know.
    snapshots: Option<Vec<Snapshot>>,
    /// The registers of the program this instruction has not given their new
    /// values yet, of whole numbers and of vectors.
    fresh: [Vec<Register>; 2],
}

/// What stands for what from an offset in the code on.
#[derive(Clone, Debug)]
struct Snapshot {
    offset: usize,
    step: Step,
    picture: Picture,
    fresh: [Vec<Register>; 2],
}

/// The registers of the host where a signal has found it, by their numbers.
#[derive(Clone, Debug)]
pub struct HostState {
    pub pc: u64,
    pub general: [u64; 16],
    pub vectors: [u128; 16],
    pub flags: u64,
}

impl<'a> Translator<'a> {
    /// Translates the instructions from an address.
    ///
    /// # Safety
    ///
    /// All that `is_code` says yes to can be read.
    pub(crate) unsafe fn translate(
        start: u64,
        origin: u64,
        is_code: &'a dyn Fn(u64) -> bool,
    ) -> Translation {
        let translator = unsafe { Self::run(start, origin, is_code, None) };
        Translation {
            spans: translator.trace.spans(),
            code: translator.asm.code,
        }
    }

    /// Finds the state of the program at an instruction of the host that is
    /// part of its code. What the instruction of the program has done already
    /// is undone, as far as it is not in memory.
    ///
    /// # Safety
    ///
    /// The instructions are the ones the code was made from, and the code was
    /// interrupted at a place where it uses memory.
    pub(crate) unsafe fn recover(
        start: u64,
        origin: u64,
        is_code: &'a dyn Fn(u64) -> bool,
        host: &HostState,
        cpu: &mut Cpu,
    ) -> Option<()> {
        let translator = unsafe { Self::run(start, origin, is_code, Some(Vec::new())) };
        let offset = (host.pc - origin) as usize;
        let mut snapshots = translator.snapshots.iter().flatten().rev();
        let snapshot = snapshots.find(|snapshot| snapshot.offset <= offset)?;
        let is_fresh = |bank: trace::Bank, held: &Held| {
            snapshot.fresh[bank as usize].contains(&held.guest)
        };
        for (index, held) in snapshot.picture.general.all() {
            if !is_fresh(trace::Bank::General, &held) {
                cpu.x[usize::from(held.guest)] = host.general[HOSTS[index] as usize];
            }
        }
        for (index, held) in snapshot.picture.vector.all() {
            if !is_fresh(trace::Bank::Vector, &held) {
                let bits = match held.valid {
                    Valid::All => u128::BITS,
                    Valid::Low(size) => 8 << size,
                };
                let value = host.vectors[index];
                cpu.v[usize::from(held.guest)] = value & (u128::MAX >> (u128::BITS - bits));
            }
        }
        if let Some(flags) = snapshot.picture.flags.of_host(host.flags) {
            cpu.flags = flags;
        }
        if let Some((rn, by)) = moved_before(&snapshot.step.op) {
            let base = &mut cpu.x[usize::from(rn)];
            *base = base.wrapping_add_signed(-by);
        }
        cpu.pc = snapshot.step.address;
        Some(())
    }

    unsafe fn run(
        start: u64,
        origin: u64,
        is_code: &'a dyn Fn(u64) -> bool,
        snapshots: Option<Vec<Snapshot>>,
    ) -> Self {
        let trace = unsafe { Trace::follow(start, is_code) };
        let count = trace.steps.len();
        let mut translator = Self {
            asm: Assembler::default(),
            origin,
            is_code,
            trace,
            needs_flags_after: vec![false; count],
            general: Bank::new(HOSTS.len()),
            vector: Bank::new(VECTORS),
            flags: FlagsIn::Memory,
            asides: Vec::new(),
            loops: (0..count).map(|_| None).collect(),
            index: 0,
            snapshots,
            fresh: Default::default(),
        };
        translator.find_needed_flags();
        translator.check_interrupt();
        translator.emit_all();
        translator.asm.finish();
        translator
    }

    /// Keeps what stands for what from here on.
    fn take_snapshot(&mut self) {
        if self.snapshots.is_none() || self.index >= self.trace.steps.len() {
            return;
        }
        let snapshot = Snapshot {
            offset: self.asm.len(),
            step: self.step(),
            picture: self.picture(),
            fresh: self.fresh.clone(),
        };
        self.snapshots.iter_mut().for_each(|all| all.push(snapshot.clone()));
    }

    fn needs_flags_at(&self, address: u64) -> bool {
        unsafe { needs_flags(address, self.is_code) }
    }

    /// Finds out behind which instructions the flags still matter.
    fn find_needed_flags(&mut self) {
        let last = self.trace.steps.last().map(|step| step.op);
        let mut are_needed = match self.trace.next {
            Some(next) => self.needs_flags_at(next),
            None => !matches!(
                last,
                Some(Op::BranchTo { .. } | Op::Branch { links: true, .. })
            ),
        };
        for index in (0..self.trace.steps.len()).rev() {
            let step = self.trace.steps[index];
            are_needed |= side_target(&step).is_some_and(|target| self.needs_flags_at(target));
            self.needs_flags_after[index] = are_needed;
            are_needed = reads_flags(&step.op) || are_needed && !sets_flags(&step.op);
        }
    }

    pub(crate) fn step(&self) -> Step {
        self.trace.steps[self.index]
    }

    pub(crate) fn peek(&self, by: usize) -> Option<Step> {
        self.trace.steps.get(self.index + by).copied()
    }

    /// Whether somebody still needs the flags this instruction sets.
    pub(crate) fn needs_own_flags(&self) -> bool {
        self.needs_flags_after[self.index]
    }

    fn emit_all(&mut self) {
        let targets: Vec<usize> = {
            let steps = self.trace.steps.iter().enumerate();
            let sides = steps.filter_map(|(index, step)| {
                let head = self.trace.find(side_target(step)?)?;
                (head <= index).then_some(head)
            });
            let next = self.trace.next.and_then(|next| self.trace.find(next));
            sides.chain(next).collect()
        };
        while self.index < self.trace.steps.len() {
            if targets.contains(&self.index) {
                self.begin_loop();
            }
            let step = self.step();
            if !matches!(step.op, Op::BranchIf { .. })
                && !self.needs_flags_before(self.index)
                && self.flags != FlagsIn::Memory
            {
                self.flags = FlagsIn::Nowhere;
            }
            self.fresh.iter_mut().for_each(Vec::clear);
            self.take_snapshot();
            self.emit(&step);
            self.general.unpin();
            self.vector.unpin();
            self.index += 1;
        }
        if let Some(next) = self.trace.next {
            self.index = self.trace.steps.len().saturating_sub(1);
            self.go(next);
        }
        while let Some(aside) = self.asides.pop() {
            self.emit_aside(aside);
        }
    }

    fn needs_flags_before(&self, index: usize) -> bool {
        let op = &self.trace.steps[index].op;
        reads_flags(op) || self.needs_flags_after[index] && !sets_flags(op)
    }

    /// Lets later instructions jump back here, with what they need most in
    /// registers.
    fn begin_loop(&mut self) {
        let start = self.index;
        let address = self.step().address;
        let steps = &self.trace.steps;
        let end = (start..steps.len())
            .rev()
            .find(|index| side_target(&steps[*index]) == Some(address))
            .unwrap_or(steps.len() - 1);
        let end = if self.trace.next == Some(address) {
            steps.len() - 1
        } else {
            end
        };
        let mut counts = [[0_u32; 32]; 2];
        let mut written = [[false; 32]; 2];
        for step in &steps[start..=end] {
            uses(&step.op, |bank, register, writes| {
                let (bank, register) = (bank as usize, usize::from(register));
                counts[bank][register] += 1;
                written[bank][register] |= writes;
            });
        }
        counts[0][usize::from(STACK)] = 0;
        self.settle_flags();
        for bank in [trace::Bank::General, trace::Bank::Vector] {
            let counts = &counts[bank as usize];
            let room = match bank {
                trace::Bank::General => HOSTS.len() - 2,
                trace::Bank::Vector => VECTORS - 2,
            };
            let mut wanted: Vec<u8> = (0..32)
                .filter(|register| counts[usize::from(*register)] > 0)
                .collect();
            wanted.sort_by_key(|register| std::cmp::Reverse(counts[usize::from(*register)]));
            wanted.truncate(room);
            self.drop_all_but(bank, &wanted);
            for register in wanted {
                match bank {
                    trace::Bank::General => {
                        self.read(register);
                    }
                    trace::Bank::Vector => {
                        self.read_vector(register, WHOLE);
                    }
                }
            }
            let held = match bank {
                trace::Bank::General => &mut self.general,
                trace::Bank::Vector => &mut self.vector,
            };
            for held in held.held.iter_mut().flatten() {
                held.is_dirty |= written[bank as usize][usize::from(held.guest)];
                held.used = WHOLE;
            }
            held.unpin();
        }
        let label = self.asm.label();
        self.asm.align(16, 0);
        self.asm.bind(label);
        self.loops[start] = Some(Loop {
            label,
            picture: self.picture(),
        });
        self.check_interrupt();
    }

    /// Stops the program here if somebody asked for that. At the start of code
    /// this is one instruction over all bytes that `invalidate` replaces.
    fn check_interrupt(&mut self) {
        let label = self.asm.label();
        let flag = Mem::at(STATE, place::IS_INTERRUPTED);
        self.asm.test_constant(false, flag, -1);
        self.asm.jump_if(Cc::NotEqual, label);
        self.asides.push(Aside::Interrupt {
            label,
            picture: self.picture(),
            address: self.step_address(),
        });
    }

    fn step_address(&self) -> u64 {
        let step = self.trace.steps.get(self.index);
        step.map(|step| step.address).or(self.trace.next).unwrap_or(0)
    }

    fn drop_all_but(&mut self, bank: trace::Bank, kept: &[u8]) {
        let held: Vec<_> = match bank {
            trace::Bank::General => self.general.all().collect(),
            trace::Bank::Vector => self.vector.all().collect(),
        };
        for (host, held) in held
            .into_iter()
            .filter(|(_, held)| !kept.contains(&held.guest))
        {
            match bank {
                trace::Bank::General => {
                    self.write_back(host, held);
                    self.general.forget(host);
                }
                trace::Bank::Vector => {
                    self.write_back_vector(host, held);
                    self.vector.forget(host);
                }
            }
        }
    }

    fn picture(&self) -> Picture {
        Picture {
            general: self.general.clone(),
            vector: self.vector.clone(),
            flags: self.flags,
        }
    }

    fn restore(&mut self, picture: Picture) {
        self.general = picture.general;
        self.vector = picture.vector;
        self.flags = picture.flags;
    }

    // Registers of whole numbers.

    fn write_back(&mut self, host: usize, held: Held) {
        if held.is_dirty {
            let to = Mem::at(STATE, place::x(held.guest));
            self.asm.store(3, to, HOSTS[host]);
        }
    }

    fn take(&mut self, guest: Register) -> (Gpr, bool) {
        let taken = self.general.take(guest);
        if let Some(evicted) = taken.evicted {
            self.write_back(taken.host, evicted);
        }
        if taken.is_new {
            self.take_snapshot();
        }
        (HOSTS[taken.host], taken.is_new)
    }

    /// The register of the host with the value of one of the program. The last
    /// number is the stack pointer.
    pub(crate) fn read(&mut self, guest: Register) -> Gpr {
        let (host, is_new) = self.take(guest);
        if is_new {
            self.asm.mov(true, host, Mem::at(STATE, place::x(guest)));
        }
        host
    }

    /// The register of the host that is to get a new value for one of the
    /// program.
    pub(crate) fn write(&mut self, guest: Register) -> Gpr {
        let (host, is_new) = self.take(guest);
        self.mark(guest);
        if is_new {
            self.fresh[trace::Bank::General as usize].push(guest);
            self.take_snapshot();
        }
        host
    }

    /// A register of the host whose value is to be changed.
    pub(crate) fn change(&mut self, guest: Register) -> Gpr {
        let host = self.read(guest);
        self.mark(guest);
        host
    }

    fn mark(&mut self, guest: Register) {
        let host = self.general.find(guest);
        if let Some(held) = host.and_then(|host| self.general.get(host)) {
            held.is_dirty = true;
        }
    }

    /// A register where the last number reads as zero, for which `spare` is
    /// used.
    pub(crate) fn read_or_zero(&mut self, guest: Register, spare: Gpr) -> Gpr {
        match guest {
            31 => {
                self.asm.mov_constant(spare, 0);
                spare
            }
            guest => self.read(guest),
        }
    }

    /// Where a result goes, which may be nowhere.
    pub(crate) fn write_or_drop(&mut self, guest: Register, spare: Gpr) -> Gpr {
        match guest {
            31 => spare,
            guest => self.write(guest),
        }
    }

    // Vectors.

    fn write_back_vector(&mut self, host: usize, held: Held) {
        if held.is_dirty {
            let host = Xmm(host as u8);
            self.clean(host, held.valid);
            let to = Mem::at(STATE, place::v(held.guest));
            self.asm.avx(STORE_ALIGNED, host.0, 0, to);
        }
    }

    /// Clears what does not stand for anything.
    fn clean(&mut self, host: Xmm, valid: Valid) {
        match valid {
            Valid::Low(3) => self.asm.avx(MOVE_LOW, host.0, 0, host),
            Valid::Low(2) => {
                self.asm
                    .avx_constant(INSERT_SINGLE, host.0, host.0, host, KEEP_LOWEST);
            }
            Valid::Low(size) => {
                let unused = 16 - (1 << size);
                for direction in [BYTES_UP, BYTES_DOWN] {
                    self.asm
                        .avx_constant(SHIFT_BYTES, direction, host.0, host, unused);
                }
            }
            Valid::All => {}
        }
    }

    fn take_vector(&mut self, guest: Register) -> (Xmm, bool) {
        let taken = self.vector.take(guest);
        if let Some(evicted) = taken.evicted {
            self.write_back_vector(taken.host, evicted);
        }
        if taken.is_new {
            self.take_snapshot();
        }
        (Xmm(taken.host as u8), taken.is_new)
    }

    /// The register of the host with a vector of the program, of which the
    /// lowest bytes are needed, two to the power of `size`.
    pub(crate) fn read_vector(&mut self, guest: Register, size: u8) -> Xmm {
        let (host, is_new) = self.take_vector(guest);
        if is_new {
            let from = Mem::at(STATE, place::v(guest));
            self.asm.avx(MOVE_ALIGNED, host.0, 0, from);
        }
        let valid = self.held(host).map_or(Valid::All, |held| held.valid);
        if let Valid::Low(low) = valid
            && size > low
        {
            self.clean(host, valid);
            if let Some(held) = self.held(host) {
                held.valid = Valid::All;
                held.used = low;
            }
        }
        host
    }

    fn held(&mut self, host: Xmm) -> Option<&mut Held> {
        self.vector.get(usize::from(host.0))
    }

    /// The register of the host that is to get a new vector, all of which is
    /// set.
    pub(crate) fn write_vector(&mut self, guest: Register) -> Xmm {
        self.write_vector_as(guest, Valid::All, WHOLE)
    }

    /// The same where only the lowest bytes count.
    pub(crate) fn write_low(&mut self, guest: Register, size: u8) -> Xmm {
        match size {
            WHOLE => self.write_vector(guest),
            size => self.write_vector_as(guest, Valid::Low(size), size),
        }
    }

    /// The same where the bytes above the lowest are zero already.
    pub(crate) fn write_clean(&mut self, guest: Register, size: u8) -> Xmm {
        self.write_vector_as(guest, Valid::All, size)
    }

    fn write_vector_as(&mut self, guest: Register, valid: Valid, used: u8) -> Xmm {
        let (host, is_new) = self.take_vector(guest);
        if let Some(held) = self.held(host) {
            held.is_dirty = true;
            held.valid = valid;
            held.used = used;
        }
        if is_new {
            self.fresh[trace::Bank::Vector as usize].push(guest);
            self.take_snapshot();
        }
        host
    }

    pub(crate) fn move_vector(&mut self, to: Xmm, from: Xmm) {
        if to != from {
            self.asm.avx(MOVE_ALIGNED, to.0, 0, from);
        }
    }

    // Flags.

    /// Puts the flags where they last, before the host's are lost.
    pub(crate) fn settle_flags(&mut self) {
        let at = |offset| Mem::at(STATE, offset);
        match self.flags {
            FlagsIn::Memory | FlagsIn::Nowhere => return,
            FlagsIn::Subtraction | FlagsIn::Addition => {
                let carry = match self.flags {
                    FlagsIn::Subtraction => Cc::NotBelow,
                    _ => Cc::Below,
                };
                self.asm.set(Cc::Sign, at(place::NEGATIVE));
                self.asm.set(Cc::Equal, at(place::ZERO));
                self.asm.set(carry, at(place::CARRY));
                self.asm.set(Cc::Overflow, at(place::OVERFLOW));
            }
            FlagsIn::Comparison => {
                self.asm.set(Cc::Below, at(place::NEGATIVE));
                self.asm.set(Cc::Equal, at(place::ZERO));
                self.asm.set(Cc::NotBelow, at(place::CARRY));
                self.asm.set(Cc::Parity, at(place::OVERFLOW));
                self.asm.set(Cc::Parity, Gpr::Rcx);
                self.asm.alu_byte_to(Alu::Or, at(place::CARRY), Gpr::Rcx);
                self.asm.alu_constant(false, Alu::Xor, Gpr::Rcx, 1);
                self.asm
                    .alu_byte_to(Alu::And, at(place::NEGATIVE), Gpr::Rcx);
                self.asm.alu_byte_to(Alu::And, at(place::ZERO), Gpr::Rcx);
            }
        }
        self.flags = FlagsIn::Memory;
    }

    /// Says that instructions of the host follow that change its flags. It may
    /// change `rcx`.
    pub(crate) fn lose_flags(&mut self) {
        let is_needed = self.needs_flags_before(self.index);
        match self.flags {
            FlagsIn::Memory | FlagsIn::Nowhere => {}
            _ if is_needed => self.settle_flags(),
            _ => self.flags = FlagsIn::Nowhere,
        }
    }

    /// What the host has to test for a condition. For flags in memory this
    /// changes its own, and `rcx`.
    pub(crate) fn test(&mut self, condition: Condition) -> Test {
        use Condition as C;
        if matches!(condition, C::Always | C::AlwaysToo) {
            return Test::Always;
        }
        if self.flags == FlagsIn::Addition && matches!(condition, C::Higher | C::LowerOrSame) {
            self.settle_flags();
        }
        match self.flags {
            FlagsIn::Subtraction => Test::If(match condition {
                C::Equal => Cc::Equal,
                C::NotEqual => Cc::NotEqual,
                C::CarrySet => Cc::NotBelow,
                C::CarryClear => Cc::Below,
                C::Negative => Cc::Sign,
                C::Positive => Cc::NoSign,
                C::Overflow => Cc::Overflow,
                C::NoOverflow => Cc::NoOverflow,
                C::Higher => Cc::Above,
                C::LowerOrSame => Cc::NotAbove,
                C::GreaterOrEqual => Cc::NotLess,
                C::Less => Cc::Less,
                C::Greater => Cc::Greater,
                _ => Cc::NotGreater,
            }),
            FlagsIn::Addition => Test::If(match condition {
                C::Equal => Cc::Equal,
                C::NotEqual => Cc::NotEqual,
                C::CarrySet => Cc::Below,
                C::CarryClear => Cc::NotBelow,
                C::Negative => Cc::Sign,
                C::Positive => Cc::NoSign,
                C::Overflow => Cc::Overflow,
                C::NoOverflow => Cc::NoOverflow,
                C::GreaterOrEqual => Cc::NotLess,
                C::Less => Cc::Less,
                C::Greater => Cc::Greater,
                _ => Cc::NotGreater,
            }),
            FlagsIn::Comparison => match condition {
                C::Equal => Test::IfOrdered(Cc::Equal),
                C::NotEqual => Test::IfUnordered(Cc::NotEqual),
                C::CarrySet | C::Positive => Test::IfUnordered(Cc::NotBelow),
                C::CarryClear | C::Negative => Test::IfOrdered(Cc::Below),
                C::Overflow => Test::If(Cc::Parity),
                C::NoOverflow => Test::If(Cc::NoParity),
                C::Higher => Test::IfUnordered(Cc::Above),
                C::LowerOrSame => Test::IfOrdered(Cc::NotAbove),
                C::GreaterOrEqual => Test::If(Cc::NotBelow),
                C::Less => Test::If(Cc::Below),
                C::Greater => Test::If(Cc::Above),
                _ => Test::If(Cc::NotAbove),
            },
            FlagsIn::Memory | FlagsIn::Nowhere => Test::If(self.test_memory(condition)),
        }
    }

    fn test_memory(&mut self, condition: Condition) -> Cc {
        use Condition as C;
        let at = |offset| Mem::at(STATE, offset);
        let one = match condition {
            C::Equal | C::NotEqual => place::ZERO,
            C::CarrySet | C::CarryClear => place::CARRY,
            C::Negative | C::Positive => place::NEGATIVE,
            C::Overflow | C::NoOverflow => place::OVERFLOW,
            C::Higher | C::LowerOrSame => {
                self.asm.load(0, None, Gpr::Rcx, at(place::CARRY));
                self.asm.compare_byte_with(Gpr::Rcx, at(place::ZERO));
                return match condition {
                    C::Higher => Cc::Above,
                    _ => Cc::NotAbove,
                };
            }
            C::GreaterOrEqual | C::Less => {
                self.asm.load(0, None, Gpr::Rcx, at(place::NEGATIVE));
                self.asm.compare_byte_with(Gpr::Rcx, at(place::OVERFLOW));
                return match condition {
                    C::GreaterOrEqual => Cc::Equal,
                    _ => Cc::NotEqual,
                };
            }
            _ => {
                self.asm.load(0, None, Gpr::Rcx, at(place::NEGATIVE));
                self.asm
                    .alu_byte_from(Alu::Xor, Gpr::Rcx, at(place::OVERFLOW));
                self.asm.alu_byte_from(Alu::Or, Gpr::Rcx, at(place::ZERO));
                return match condition {
                    C::Greater => Cc::Equal,
                    _ => Cc::NotEqual,
                };
            }
        };
        self.asm.compare_byte(at(one), 0);
        match condition as u8 % 2 {
            0 => Cc::NotEqual,
            _ => Cc::Equal,
        }
    }

    pub(crate) fn jump_if(&mut self, test: Test, to: Label) {
        match test {
            Test::Always => self.asm.jump(to),
            Test::Never => {}
            Test::If(cc) => self.asm.jump_if(cc, to),
            Test::IfOrdered(cc) => {
                let past = self.asm.label();
                self.asm.jump_if(Cc::Parity, past);
                self.asm.jump_if(cc, to);
                self.asm.bind(past);
            }
            Test::IfUnordered(cc) => {
                self.asm.jump_if(Cc::Parity, to);
                self.asm.jump_if(cc, to);
            }
        }
    }

    /// Whether the condition does not hold.
    pub(crate) const fn inverted(test: Test) -> Test {
        match test {
            Test::Always => Test::Never,
            Test::Never => Test::Always,
            Test::If(cc) => Test::If(cc.inverted()),
            Test::IfOrdered(cc) => Test::IfUnordered(cc.inverted()),
            Test::IfUnordered(cc) => Test::IfOrdered(cc.inverted()),
        }
    }

    // Memory.

    /// Finds where a place is, and what has to be added to its base later. The
    /// flags of the host stay. It may change `rax`.
    pub(crate) fn locate(&mut self, at: Place) -> (Mem, Option<(Gpr, i32)>) {
        match at {
            Place::Offset { rn, offset } => (Mem::at(self.read(rn), offset as i32), None),
            Place::Before { rn, offset } => {
                let base = self.change(rn);
                self.asm.lea(true, base, Mem::at(base, offset as i32));
                (Mem::at(base, 0), None)
            }
            Place::After { rn, offset } => {
                let base = self.change(rn);
                (Mem::at(base, 0), Some((base, offset as i32)))
            }
            Place::Indexed {
                rn,
                rm,
                extend,
                shift,
            } => {
                let base = self.read(rn);
                if rm == 31 {
                    return (Mem::at(base, 0), None);
                }
                let mut index = self.read(rm);
                if extend.size < 3 {
                    self.extend(Gpr::Rax, index, extend);
                    index = Gpr::Rax;
                }
                let mut scale = shift;
                if scale > 3 {
                    let twice = Mem {
                        base: index,
                        index: Some((index, 0)),
                        offset: 0,
                    };
                    self.asm.lea(true, Gpr::Rax, twice);
                    index = Gpr::Rax;
                    scale -= 1;
                }
                let place = Mem {
                    base,
                    index: Some((index, scale)),
                    offset: 0,
                };
                (place, None)
            }
        }
    }

    pub(crate) fn extend(&mut self, to: Gpr, from: Gpr, extend: Extend) {
        self.asm
            .load(extend.size, extend.is_signed.then_some(true), to, from);
    }

    pub(crate) fn finish_place(&mut self, after: Option<(Gpr, i32)>) {
        if let Some((base, offset)) = after {
            self.asm.lea(true, base, Mem::at(base, offset));
        }
    }

    // Leaving and coming back.

    /// Has the interpreter do the instruction.
    pub(crate) fn assist(&mut self) {
        let step = self.step();
        self.lose_flags();
        let sets = sets_flags(&step.op);
        if self.flags != FlagsIn::Memory && (reads_flags(&step.op) || sets) {
            self.flags = FlagsIn::Memory;
        }
        self.write_all_back();
        self.call_assist(&step);
        let mut written = Vec::new();
        uses(&step.op, |bank, register, writes| {
            if bank == trace::Bank::General && writes {
                written.push(register);
            }
        });
        let is_known = matches!(
            step.op,
            Op::Vector(_)
                | Op::Unary { .. }
                | Op::FloatUnary { .. }
                | Op::FloatConvert { .. }
                | Op::FloatBinary { .. }
                | Op::FloatFused { .. }
                | Op::FloatToInteger { .. }
                | Op::IntegerToFloat { .. }
        );
        if let Op::Vector(vector) = step.op {
            written.push(vector.rd);
        }
        let held: Vec<_> = self.general.all().collect();
        for (host, held) in held {
            if !is_known || host >= KEPT_BY_CALLS || written.contains(&held.guest) {
                self.general.forget(host);
            }
        }
        for host in 0..VECTORS {
            self.vector.forget(host);
        }
    }

    fn call_assist(&mut self, step: &Step) {
        self.asm
            .lea(true, Gpr::Rdi, Mem::at(STATE, -crate::context::BIAS));
        self.asm.mov_constant(Gpr::Rsi, step.word.into());
        self.asm.mov_constant(Gpr::Rdx, step.address);
        self.asm.mov(true, Gpr::Rax, Mem::at(STATE, place::ASSIST));
        self.asm.call(Gpr::Rax);
    }

    /// Writes all registers to memory, where they stay known.
    fn write_all_back(&mut self) {
        let held: Vec<_> = self.general.all().collect();
        for (host, held) in held {
            self.write_back(host, held);
            if let Some(held) = self.general.get(host) {
                held.is_dirty = false;
            }
        }
        let held: Vec<_> = self.vector.all().collect();
        for (host, held) in held {
            self.write_back_vector(host, held);
            if let Some(held) = self.vector.get(host) {
                if held.is_dirty {
                    held.valid = Valid::All;
                }
                held.is_dirty = false;
            }
        }
    }

    /// Goes to code beside this that has the interpreter do the instruction
    /// again, if a test says so. The code after `back` then follows.
    pub(crate) fn assist_if(&mut self, test: Test, back: Label) {
        let label = self.asm.label();
        self.jump_if(test, label);
        self.asides.push(Aside::Assist {
            label,
            back,
            picture: self.picture(),
            step: self.step(),
        });
    }

    fn emit_aside(&mut self, aside: Aside) {
        match aside {
            Aside::Exit {
                label,
                picture,
                target,
            } => {
                self.asm.bind(label);
                self.restore(picture);
                self.go(target);
            }
            Aside::Interrupt {
                label,
                picture,
                address,
            } => {
                self.asm.bind(label);
                self.restore(picture);
                self.go_on(address);
            }
            Aside::Assist {
                label,
                back,
                picture,
                step,
            } => {
                self.asm.bind(label);
                let general: Vec<_> = picture.general.all().collect();
                let vector: Vec<_> = picture.vector.all().collect();
                for (host, held) in &general {
                    self.write_back(*host, *held);
                }
                for (host, held) in vector.iter().filter(|(_, held)| held.is_dirty) {
                    let to = Mem::at(STATE, place::v(held.guest));
                    self.asm.avx(STORE_ALIGNED, *host as u8, 0, to);
                }
                self.call_assist(&step);
                for (host, held) in general {
                    let from = Mem::at(STATE, place::x(held.guest));
                    self.asm.mov(true, HOSTS[host], from);
                }
                for (host, held) in vector {
                    let from = Mem::at(STATE, place::v(held.guest));
                    self.asm.avx(MOVE_ALIGNED, host as u8, 0, from);
                }
                self.asm.jump(back);
            }
        }
    }

    /// Goes to another address if a test says so.
    pub(crate) fn go_if(&mut self, test: Test, target: u64) {
        if test == Test::Never {
            return;
        }
        let label = self.asm.label();
        self.jump_if(test, label);
        self.asides.push(Aside::Exit {
            label,
            picture: self.picture(),
            target,
        });
    }

    /// Goes to another address, with everything where it is looked for there.
    fn go(&mut self, target: u64) {
        let head = self.trace.find(target);
        let head = head.and_then(|head| self.loops[head].as_ref());
        if let Some(Loop { label, picture }) = head {
            let (label, picture) = (*label, picture.clone());
            self.become_like(&picture);
            return self.asm.jump(label);
        }
        if self.flags != FlagsIn::Nowhere && self.needs_flags_at(target) {
            self.settle_flags();
        }
        self.write_all_back();
        self.leave_for(target);
    }

    /// Arranges registers as they were at the beginning of a loop.
    fn become_like(&mut self, wanted: &Picture) {
        if wanted.flags == FlagsIn::Memory {
            self.settle_flags();
        }
        let general: Vec<_> = self.general.all().collect();
        for (host, held) in general {
            let same = wanted.general.held[host];
            if same.is_none_or(|same| same.guest != held.guest || held.is_dirty && !same.is_dirty) {
                self.write_back(host, held);
            }
        }
        let vector: Vec<_> = self.vector.all().collect();
        for (host, held) in vector {
            let same = wanted.vector.held[host];
            if same.is_none_or(|same| same.guest != held.guest || held.is_dirty && !same.is_dirty) {
                self.write_back_vector(host, held);
            } else {
                self.clean(Xmm(host as u8), held.valid);
            }
        }
        for (host, held) in wanted.general.all() {
            if self.general.held[host].is_none_or(|now| now.guest != held.guest) {
                let from = Mem::at(STATE, place::x(held.guest));
                self.asm.mov(true, HOSTS[host], from);
            }
        }
        for (host, held) in wanted.vector.all() {
            if self.vector.held[host].is_none_or(|now| now.guest != held.guest) {
                let from = Mem::at(STATE, place::v(held.guest));
                self.asm.avx(MOVE_ALIGNED, host as u8, 0, from);
            }
        }
    }

    /// Jumps to an address over code that can be led there directly later.
    fn leave_for(&mut self, target: u64) {
        self.asm.align(4, 1);
        self.asm.byte(0xe9);
        let place = self.origin + self.asm.len() as u64;
        self.asm.int(0);
        self.asm.mov_constant(Gpr::Rax, target);
        self.asm.store(3, Mem::at(STATE, place::PC), Gpr::Rax);
        self.asm.mov_constant(Gpr::Rdx, place);
        self.leave(Reason::Link);
    }

    fn leave(&mut self, reason: Reason) {
        self.asm.mov_constant(Gpr::Rax, reason as u64);
        self.asm.jump_to(Mem::at(STATE, place::LEAVE));
    }

    /// Stops at the instruction for whoever runs the code.
    pub(crate) fn stop(&mut self) {
        self.lose_flags();
        self.write_all_back();
        self.asm.mov_constant(Gpr::Rax, self.step().address);
        self.asm.store(3, Mem::at(STATE, place::PC), Gpr::Rax);
        self.leave(Reason::Stop);
    }

    /// Goes on with the next instruction once the state of the processor is
    /// looked at again.
    pub(crate) fn go_on(&mut self, address: u64) {
        self.write_all_back();
        self.asm.mov_constant(Gpr::Rax, address);
        self.asm.store(3, Mem::at(STATE, place::PC), Gpr::Rax);
        self.leave(Reason::Look);
    }

    pub(crate) fn branch(&mut self, links: bool, target: u64) {
        if links {
            let next = self.step().address.wrapping_add(LEN);
            let link = self.write(LINK);
            self.asm.mov_constant(link, next);
            self.go(target);
        }
    }

    /// Goes to the address in a register, over the cache of what is known.
    pub(crate) fn branch_to(&mut self, rn: Register, links: bool) {
        const ENTRY_BITS: u8 = 4;
        self.flags = FlagsIn::Nowhere;
        let target = self.read_or_zero(rn, Gpr::Rax);
        if target != Gpr::Rax {
            self.asm.mov(true, Gpr::Rax, target);
        }
        if links {
            let next = self.step().address.wrapping_add(LEN);
            let link = self.write(LINK);
            self.asm.mov_constant(link, next);
        }
        self.write_all_back();
        let missing = self.asm.label();
        self.asm.mov(false, Gpr::Rcx, Gpr::Rax);
        let mask = (CACHE_LEN as i32 - 1) << 2;
        self.asm.alu_constant(false, Alu::And, Gpr::Rcx, mask);
        self.asm
            .shift(false, ShiftBy::Left, Gpr::Rcx, ENTRY_BITS - 2);
        let entry = |offset| Mem {
            base: STATE,
            index: Some((Gpr::Rcx, 0)),
            offset: place::CACHE + offset,
        };
        self.asm.alu(true, Alu::Compare, Gpr::Rax, entry(0));
        self.asm.jump_if(Cc::NotEqual, missing);
        self.asm.jump_to(entry(8));
        self.asm.bind(missing);
        self.asm.store(3, Mem::at(STATE, place::PC), Gpr::Rax);
        self.leave(Reason::Look);
    }

    /// Skips the following instructions, which are done already.
    pub(crate) fn skip(&mut self, count: usize) {
        self.index += count;
    }

    /// Whether another instruction jumps back to one of those that follow.
    pub(crate) fn is_entered(&self, by: usize) -> bool {
        let Some(step) = self.peek(by) else {
            return false;
        };
        let steps = self.trace.steps.iter();
        self.trace.next == Some(step.address)
            || steps
                .filter_map(side_target)
                .any(|target| target == step.address)
    }
}

/// The code that takes the place of the beginning of some that is out of date:
/// it leaves for the address again.
pub(crate) fn detour(address: u64) -> Vec<u8> {
    let mut asm = Assembler::default();
    asm.mov_constant(Gpr::Rax, address);
    asm.store(3, Mem::at(STATE, place::PC), Gpr::Rax);
    asm.mov_constant(Gpr::Rax, Reason::Look as u64);
    asm.jump_to(Mem::at(STATE, place::LEAVE));
    asm.code
}
