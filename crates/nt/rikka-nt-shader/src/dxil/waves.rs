use super::Lowering;
use super::module::ValueId;
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, built_in, capability, group, op};
use crate::{Error, Result};

const SCOPE_SUBGROUP: u32 = 3;
const REDUCE: u32 = 0;
const EXCLUSIVE: u32 = 2;
const EXCLUSIVE_BY_PARTITION: u32 = 8;

impl Lowering<'_> {
    fn ballot(&mut self, condition: Id) -> Value {
        self.needs(&[capability::GROUP_BALLOT]);
        let scope = self.number(SCOPE_SUBGROUP);
        self.compute(group::BALLOT, Kind::Unsigned, 4, &[scope, condition])
    }

    fn lane(&mut self, name: u32) -> Id {
        self.needs(&[capability::GROUP]);
        self.own_input(name).id
    }

    fn sum_kind(&self, kind: Kind, how: u32, is_signed: bool) -> u16 {
        match (how, kind.is_real(), is_signed) {
            (0, true, _) => group::F_ADD,
            (0, ..) => group::I_ADD,
            (1, true, _) => group::F_MUL,
            (1, ..) => group::I_MUL,
            (2, true, _) => group::F_MIN,
            (2, _, true) => group::S_MIN,
            (2, ..) => group::U_MIN,
            (_, true, _) => group::F_MAX,
            (_, _, true) => group::S_MAX,
            _ => group::U_MAX,
        }
    }

    fn partitioned_kind(&self, kind: Kind, how: u32, is_signed: bool) -> u16 {
        const PRODUCT: u32 = 4;
        match how {
            1 => group::AND,
            2 => group::OR,
            3 => group::XOR,
            PRODUCT => self.sum_kind(kind, 1, is_signed),
            _ => self.sum_kind(kind, 0, is_signed),
        }
    }

    pub(super) fn wave_match(&mut self, value: ValueId) -> Result<[Id; 4]> {
        self.needs(&[capability::GROUP_PARTITIONED]);
        let value = self.typed(value)?;
        let lanes = self.compute(group::PARTITION, Kind::Unsigned, 4, &[value.id]);
        Ok(std::array::from_fn(|part| self.pick(lanes, &[part]).id))
    }

    pub(super) fn wave(&mut self, number: u32, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        let scope = self.number(SCOPE_SUBGROUP);
        Ok(match number {
            110 => {
                self.needs(&[capability::GROUP]);
                self.compute(group::ELECT, Kind::Bool, 1, &[scope]).id
            }
            111 => self.lane(built_in::SUBGROUP_INVOCATION),
            112 => self.lane(built_in::SUBGROUP_SIZE),
            113..=115 => {
                self.needs(&[capability::GROUP_VOTE]);
                let operation = [group::ANY, group::ALL, group::ALL_EQUAL][number as usize - 113];
                let value = self.value(arguments[1])?;
                self.compute(operation, Kind::Bool, 1, &[scope, value]).id
            }
            117 => {
                self.needs(&[capability::GROUP_SHUFFLE]);
                let (value, lane) = (self.value(arguments[1])?, self.value(arguments[2])?);
                self.compute(group::SHUFFLE, wanted, 1, &[scope, value, lane])
                    .id
            }
            118 => {
                self.needs(&[capability::GROUP_BALLOT]);
                let value = self.value(arguments[1])?;
                self.compute(group::BROADCAST_FIRST, wanted, 1, &[scope, value])
                    .id
            }
            119 | 121 => {
                self.needs(&[capability::GROUP_ARITHMETIC]);
                let value = self.typed(arguments[1])?;
                let how = self.fixed(arguments[2])?;
                let is_signed = self.fixed(arguments[3])? == 0;
                let operation = self.sum_kind(value.kind, how, is_signed);
                let over = if number == 119 { REDUCE } else { EXCLUSIVE };
                self.compute(operation, wanted, 1, &[scope, over, value.id])
                    .id
            }
            120 => {
                self.needs(&[capability::GROUP_ARITHMETIC]);
                let value = self.value(arguments[1])?;
                let operation = match self.fixed(arguments[2])? {
                    0 => group::AND,
                    1 => group::OR,
                    _ => group::XOR,
                };
                self.compute(operation, wanted, 1, &[scope, REDUCE, value])
                    .id
            }
            122 | 123 => self.quad(number, arguments, wanted)?,
            166 => {
                self.needs(&[capability::GROUP_PARTITIONED]);
                let value = self.typed(arguments[1])?;
                let partition = self.vector(&arguments[2..6])?;
                let how = self.fixed(arguments[6])?;
                let is_signed = self.fixed(arguments[7])? == 0;
                let operation = self.partitioned_kind(value.kind, how, is_signed);
                let operands = [scope, EXCLUSIVE_BY_PARTITION, value.id, partition.id];
                self.compute(operation, wanted, 1, &operands).id
            }
            167 => {
                let condition = self.value(arguments[1])?;
                let ballot = self.ballot(condition);
                let partition = self.vector(&arguments[2..6])?;
                let both = [ballot.id, partition.id];
                let counted = self.compute(op::BITWISE_AND, Kind::Unsigned, 4, &both);
                let operands = [scope, EXCLUSIVE, counted.id];
                self.compute(group::BALLOT_COUNT, Kind::Unsigned, 1, &operands)
                    .id
            }
            135 | 136 => {
                let condition = self.value(arguments[1])?;
                let ballot = self.ballot(condition);
                let over = if number == 135 { REDUCE } else { EXCLUSIVE };
                self.compute(
                    group::BALLOT_COUNT,
                    Kind::Unsigned,
                    1,
                    &[scope, over, ballot.id],
                )
                .id
            }
            222 => {
                self.needs(&[capability::GROUP_QUAD, capability::GROUP_VOTE]);
                self.quad_vote(arguments)?
            }
            number => return Err(Error::Unsupported(format!("operation {number}"))),
        })
    }

    fn quad(&mut self, number: u32, arguments: &[ValueId], wanted: Kind) -> Result<Id> {
        const READ_AT: u32 = 122;
        self.needs(&[capability::GROUP_QUAD]);
        let scope = self.number(SCOPE_SUBGROUP);
        let value = self.value(arguments[1])?;
        if number == READ_AT {
            let lane = self.value(arguments[2])?;
            return Ok(self
                .compute(group::QUAD_BROADCAST, wanted, 1, &[scope, value, lane])
                .id);
        }
        let direction = self.fixed(arguments[2])?;
        let direction = self.number(direction);
        Ok(self
            .compute(group::QUAD_SWAP, wanted, 1, &[scope, value, direction])
            .id)
    }

    fn quad_vote(&mut self, arguments: &[ValueId]) -> Result<Id> {
        const ANY: u32 = 0;
        let condition = self.value(arguments[1])?;
        let is_any = self.fixed(arguments[2])? == ANY;
        let scope = self.number(SCOPE_SUBGROUP);
        let operation = if is_any {
            op::LOGICAL_OR
        } else {
            op::LOGICAL_AND
        };
        let mut all = condition;
        for direction in 0..3 {
            let direction = self.number(direction);
            let other = self.compute(
                group::QUAD_SWAP,
                Kind::Bool,
                1,
                &[scope, condition, direction],
            );
            all = self.compute(operation, Kind::Bool, 1, &[all, other.id]).id;
        }
        Ok(all)
    }

    pub(super) fn wave_ballot(&mut self, condition: ValueId) -> Result<[Id; 4]> {
        let condition = self.value(condition)?;
        let ballot = self.ballot(condition);
        Ok(std::array::from_fn(|part| self.pick(ballot, &[part]).id))
    }
}
