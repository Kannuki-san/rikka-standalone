use super::Lowering;
use super::code::operation;
use super::module::{Operation, ValueId};
use crate::emit::memory::step_of;

mod operator {
    pub(super) const ADD: u32 = 0;
    pub(super) const SUBTRACT: u32 = 1;
    pub(super) const MULTIPLY: u32 = 2;
    pub(super) const SHIFT_LEFT: u32 = 7;
    pub(super) const AND: u32 = 10;
    pub(super) const OR: u32 = 11;
}

mod function {
    pub(super) const SIGNED_MAD: u32 = 48;
    pub(super) const UNSIGNED_MAD: u32 = 49;
    pub(super) const INSERT_BITS: u32 = 53;
}

impl Lowering<'_> {
    pub(super) fn known_step(&self, value: ValueId) -> u32 {
        const DEPTH: u32 = 6;
        self.step_within(value, DEPTH)
    }

    fn step_within(&self, value: ValueId, depth: u32) -> u32 {
        const GREATEST: u32 = 1 << 31;
        if let Some(number) = self.constant_number(value) {
            return step_of(number as u32);
        }
        if depth == 0 {
            return 1;
        }
        let step = |value: ValueId| self.step_within(value, depth - 1);
        let shifted = |step: u32, by: ValueId| {
            let by = self.constant_number(by).unwrap_or_default() as u32 & 31;
            1 << (step.trailing_zeros() + by).min(GREATEST.trailing_zeros())
        };
        let product = |first: u32, second: u32| first.saturating_mul(second).min(GREATEST);
        let (operator, [first, second]) = match operation(self.function, value) {
            Some(Operation::Binary {
                operator, operands, ..
            }) => (operator, operands),
            Some(Operation::Call { arguments, .. }) => {
                let number = arguments.first().and_then(|it| self.constant_number(*it));
                return match (number.map(|number| number as u32), &arguments[1..]) {
                    (Some(function::SIGNED_MAD | function::UNSIGNED_MAD), [a, b, c]) => {
                        product(step(*a), step(*b)).min(step(*c))
                    }
                    (Some(function::INSERT_BITS), [_, offset, value, into]) => {
                        shifted(step(*value), *offset).min(step(*into))
                    }
                    _ => 1,
                };
            }
            _ => return 1,
        };
        match *operator {
            operator::ADD | operator::SUBTRACT | operator::OR => step(*first).min(step(*second)),
            operator::MULTIPLY => product(step(*first), step(*second)),
            operator::AND => step(*first).max(step(*second)),
            operator::SHIFT_LEFT => shifted(step(*first), *second),
            _ => 1,
        }
    }
}
