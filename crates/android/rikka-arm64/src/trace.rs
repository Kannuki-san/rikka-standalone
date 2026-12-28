use std::ops::Range;

use crate::decode::decode;
use crate::op::{Op, Register};

/// How many instructions are translated together at most.
const LONGEST: usize = 128;
/// How far ahead is looked for whether flags are still needed.
const LOOK_AHEAD: u64 = 12;
const LEN: u64 = 4;
const CONTROL: u16 = 0xda20;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub(crate) address: u64,
    pub(crate) word: u32,
    pub(crate) op: Op,
}

/// Instructions that follow each other, the way they mostly run.
#[derive(Clone, Debug)]
pub(crate) struct Trace {
    pub(crate) steps: Vec<Step>,
    /// Where it goes on after the last one, unless that says so itself.
    pub(crate) next: Option<u64>,
}

unsafe fn step(address: u64) -> Step {
    let word = unsafe { (address as *const u32).read() };
    Step {
        address,
        word,
        op: decode(word),
    }
}

/// Whether nothing comes after an instruction that it does not name itself.
pub(crate) fn ends(op: &Op) -> bool {
    match op {
        Op::Undefined
        | Op::Supervisor
        | Op::Halt(_)
        | Op::Break(_)
        | Op::BranchTo { .. }
        | Op::InvalidateInstructions { .. }
        | Op::Branch { links: true, .. } => true,
        Op::WriteSystem { register, .. } => *register == CONTROL,
        _ => false,
    }
}

/// Where an instruction may jump to, if it does not always.
pub(crate) fn side_target(step: &Step) -> Option<u64> {
    match step.op {
        Op::BranchIf { offset, .. }
        | Op::CompareAndBranch { offset, .. }
        | Op::TestAndBranch { offset, .. } => Some(step.address.wrapping_add_signed(offset)),
        _ => None,
    }
}

pub(crate) fn sets_flags(op: &Op) -> bool {
    match op {
        Op::AddConstant { sets_flags, .. }
        | Op::Add { sets_flags, .. }
        | Op::AddExtended { sets_flags, .. }
        | Op::AddCarry { sets_flags, .. } => *sets_flags,
        Op::LogicConstant { logic, .. } | Op::Logic { logic, .. } => {
            *logic == crate::op::Logic::AndSettingFlags
        }
        Op::CompareIf { .. } | Op::FloatCompare { .. } | Op::FloatCompareIf { .. } => true,
        Op::WriteSystem { .. } => true,
        _ => false,
    }
}

pub(crate) fn reads_flags(op: &Op) -> bool {
    match op {
        Op::AddCarry { .. }
        | Op::CompareIf { .. }
        | Op::FloatCompareIf { .. }
        | Op::BranchIf { .. }
        | Op::Select { .. }
        | Op::FloatSelect { .. }
        | Op::ReadSystem { .. }
        | Op::WriteSystem { .. }
        | Op::Supervisor
        | Op::Halt(_)
        | Op::Break(_)
        | Op::Undefined
        | Op::InvalidateInstructions { .. } => true,
        _ => false,
    }
}

/// Whether what an address leads to reads the flags before it sets them. By
/// the rules of functions nobody keeps something in them over a call.
pub(crate) unsafe fn needs_flags(address: u64, is_code: &dyn Fn(u64) -> bool) -> bool {
    let addresses = (0..LOOK_AHEAD).map(|index| address.wrapping_add(index * LEN));
    for address in addresses {
        if !is_code(address) {
            return true;
        }
        let op = unsafe { step(address) }.op;
        if reads_flags(&op) {
            return true;
        }
        if sets_flags(&op) || matches!(op, Op::BranchTo { .. } | Op::Branch { links: true, .. }) {
            return false;
        }
        if matches!(op, Op::Branch { .. })
            || side_target(&Step {
                address,
                word: 0,
                op,
            })
            .is_some()
        {
            return true;
        }
    }
    true
}

impl Trace {
    /// Follows the instructions from an address, over jumps that always happen.
    pub(crate) unsafe fn follow(start: u64, is_code: &dyn Fn(u64) -> bool) -> Self {
        let mut steps: Vec<Step> = Vec::new();
        let mut address = start;
        loop {
            let is_known = steps.iter().any(|step| step.address == address);
            if is_known || steps.len() == LONGEST || !is_code(address) {
                return Self {
                    steps,
                    next: Some(address),
                };
            }
            let step = unsafe { step(address) };
            steps.push(step);
            if ends(&step.op) {
                return Self { steps, next: None };
            }
            address = match step.op {
                Op::Branch { offset, .. } => address.wrapping_add_signed(offset),
                _ => address.wrapping_add(LEN),
            };
        }
    }

    /// Where the instructions lie.
    pub(crate) fn spans(&self) -> Box<[Range<u64>]> {
        let mut spans: Vec<Range<u64>> = Vec::new();
        for step in &self.steps {
            let end = step.address.wrapping_add(LEN);
            match spans.last_mut() {
                Some(last) if last.end == step.address => last.end = end,
                _ => spans.push(step.address..end),
            }
        }
        spans.into()
    }

    pub(crate) fn find(&self, address: u64) -> Option<usize> {
        self.steps.iter().position(|step| step.address == address)
    }
}

/// The registers an instruction names, those of the program first and vectors
/// second. Each comes with whether it is written.
pub(crate) fn uses(op: &Op, mut of: impl FnMut(Bank, Register, bool)) {
    use Bank::{General, Vector};
    let mut place = |place: &crate::op::Place, of: &mut dyn FnMut(Bank, Register, bool)| {
        use crate::op::Place;
        match *place {
            Place::Offset { rn, .. } => of(General, rn, false),
            Place::Before { rn, .. } | Place::After { rn, .. } => of(General, rn, true),
            Place::Indexed { rn, rm, .. } => {
                of(General, rn, false);
                of(General, rm, false);
            }
        }
    };
    match op {
        Op::AddConstant { rd, rn, .. }
        | Op::LogicConstant { rd, rn, .. }
        | Op::BitField { rd, rn, .. }
        | Op::Unary { rd, rn, .. } => {
            of(General, *rn, false);
            of(General, *rd, true);
        }
        Op::Address { rd, .. } | Op::MoveWide { rd, .. } => of(General, *rd, true),
        Op::Extract { rd, rn, rm, .. }
        | Op::Logic { rd, rn, rm, .. }
        | Op::Add { rd, rn, rm, .. }
        | Op::AddExtended { rd, rn, rm, .. }
        | Op::AddCarry { rd, rn, rm, .. }
        | Op::Select { rd, rn, rm, .. }
        | Op::Binary { rd, rn, rm, .. }
        | Op::MultiplyHigh { rd, rn, rm, .. } => {
            of(General, *rn, false);
            of(General, *rm, false);
            of(General, *rd, true);
        }
        Op::MultiplyAdd { rd, rn, rm, ra, .. } | Op::MultiplyAddLong { rd, rn, rm, ra, .. } => {
            of(General, *rn, false);
            of(General, *rm, false);
            of(General, *ra, false);
            of(General, *rd, true);
        }
        Op::Load { rt, place: at, .. } => {
            place(at, &mut of);
            of(General, *rt, true);
        }
        Op::Store { rt, place: at, .. } => {
            place(at, &mut of);
            of(General, *rt, false);
        }
        Op::LoadPair {
            rt, rt2, place: at, ..
        } => {
            place(at, &mut of);
            of(General, *rt, true);
            of(General, *rt2, true);
        }
        Op::StorePair {
            rt, rt2, place: at, ..
        } => {
            place(at, &mut of);
            of(General, *rt, false);
            of(General, *rt2, false);
        }
        Op::LoadVector { rt, place: at, .. } => {
            place(at, &mut of);
            of(Vector, *rt, true);
        }
        Op::StoreVector { rt, place: at, .. } => {
            place(at, &mut of);
            of(Vector, *rt, false);
        }
        Op::LoadVectorPair {
            rt, rt2, place: at, ..
        } => {
            place(at, &mut of);
            of(Vector, *rt, true);
            of(Vector, *rt2, true);
        }
        Op::StoreVectorPair {
            rt, rt2, place: at, ..
        } => {
            place(at, &mut of);
            of(Vector, *rt, false);
            of(Vector, *rt2, false);
        }
        Op::CompareAndBranch { rt, .. } | Op::TestAndBranch { rt, .. } => of(General, *rt, false),
        Op::FloatUnary { rd, rn, .. } | Op::FloatConvert { rd, rn, .. } => {
            of(Vector, *rn, false);
            of(Vector, *rd, true);
        }
        Op::FloatBinary { rd, rn, rm, .. } | Op::FloatSelect { rd, rn, rm, .. } => {
            of(Vector, *rn, false);
            of(Vector, *rm, false);
            of(Vector, *rd, true);
        }
        Op::FloatFused { rd, rn, rm, ra, .. } => {
            of(Vector, *rn, false);
            of(Vector, *rm, false);
            of(Vector, *ra, false);
            of(Vector, *rd, true);
        }
        Op::FloatCompare { rn, rm, .. } => {
            of(Vector, *rn, false);
            if let Some(rm) = rm {
                of(Vector, *rm, false);
            }
        }
        Op::FloatToInteger { rd, rn, .. } | Op::MoveFromVector { rd, rn, .. } => {
            of(Vector, *rn, false);
            of(General, *rd, true);
        }
        Op::IntegerToFloat { rd, rn, .. } | Op::MoveToVector { rd, rn, .. } => {
            of(General, *rn, false);
            of(Vector, *rd, true);
        }
        Op::Vector(vector) => {
            of(Vector, vector.rn, false);
            of(Vector, vector.rm, false);
            of(Vector, vector.rd, true);
        }
        _ => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bank {
    General,
    Vector,
}
