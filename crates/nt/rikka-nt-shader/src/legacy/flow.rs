use super::arithmetic::{comparison, source};
use super::decode::{File, Instruction, op as code};
use super::machine::{Machine, Variable};
use crate::emit::values::{Kind, Value};
use crate::spirv::{Id, op};
use crate::{Error, Result};

#[derive(Clone, Copy, Debug)]
pub(super) enum Block {
    Branch {
        other: Option<Id>,
        end: Id,
    },
    Loop {
        head: Id,
        next: Id,
        end: Id,
        left: Variable,
        counter: Option<(Value, Value)>,
    },
}

impl Machine<'_> {
    pub(super) fn translate_all(&mut self, all: &[Instruction]) -> Result<()> {
        self.translate_from(0, all)?;
        if self.blocks.is_empty() {
            Ok(())
        } else {
            Err(Error::ControlFlow)
        }
    }

    fn translate_from(&mut self, start: usize, all: &[Instruction]) -> Result<()> {
        for instruction in &all[start..] {
            if instruction.op == code::RET {
                break;
            }
            self.translate(instruction, all)?;
        }
        Ok(())
    }

    fn translate(&mut self, instruction: &Instruction, all: &[Instruction]) -> Result<()> {
        let from = &instruction.from;
        match instruction.op {
            code::NOP
            | code::DCL
            | code::DEF
            | code::DEFI
            | code::DEFB
            | code::PHASE
            | code::LABEL => {}
            code::CALL => self.call(source(from, 0)?.number, all)?,
            code::CALLNZ => {
                let holds = self.condition(source(from, 1)?)?;
                self.begin_branch(holds);
                self.call(source(from, 0)?.number, all)?;
                self.end_branch()?;
            }
            code::IF => {
                let holds = self.condition(source(from, 0)?)?;
                self.begin_branch(holds);
            }
            code::IFC => {
                let holds = self.compared(instruction)?;
                self.begin_branch(holds);
            }
            code::ELSE => self.begin_other()?,
            code::ENDIF => self.end_branch()?,
            code::REP => {
                let row = self.integers(source(from, 0)?.number);
                self.begin_loop(row, false);
            }
            code::LOOP => {
                let row = self.integers(source(from, 1)?.number);
                self.begin_loop(row, true);
            }
            code::ENDREP | code::ENDLOOP => self.end_loop()?,
            code::BREAK => self.leave_loop()?,
            code::BREAKC => {
                let holds = self.compared(instruction)?;
                self.leave_if(holds)?;
            }
            code::BREAKP => {
                let holds = self.condition(source(from, 0)?)?;
                self.leave_if(holds)?;
            }
            _ => {
                if !self.compute(instruction)? && !self.texture(instruction)? {
                    return Err(Error::UnknownOperation(instruction.op.into()));
                }
            }
        }
        Ok(())
    }

    fn compared(&mut self, instruction: &Instruction) -> Result<Value> {
        let a = self.load_one(source(&instruction.from, 0)?)?;
        let b = self.load_one(source(&instruction.from, 1)?)?;
        Ok(self.compare(comparison(instruction.control)?, a, b))
    }

    fn call(&mut self, label: u32, all: &[Instruction]) -> Result<()> {
        let start = all.iter().position(|instruction| {
            instruction.op == code::LABEL
                && instruction
                    .from
                    .first()
                    .is_some_and(|operand| operand.number == label)
        });
        let start = start.ok_or_else(|| Error::Undeclared(format!("l{label}")))?;
        self.translate_from(start + 1, all)
    }

    fn begin_branch(&mut self, holds: Value) {
        let build = &mut self.emit.build;
        let (yes, other, end) = (build.id(), build.id(), build.id());
        build.emit(op::SELECTION_MERGE, &[end, 0]);
        build.emit(op::BRANCH_CONDITIONAL, &[holds.id, yes, other]);
        build.label(yes);
        let other = Some(other);
        self.blocks.push(Block::Branch { other, end });
    }

    fn begin_other(&mut self) -> Result<()> {
        let Some(Block::Branch { other, end }) = self.blocks.last_mut() else {
            return Err(Error::ControlFlow);
        };
        let (label, end) = (other.take().ok_or(Error::ControlFlow)?, *end);
        self.emit.build.emit(op::BRANCH, &[end]);
        self.emit.build.label(label);
        Ok(())
    }

    fn end_branch(&mut self) -> Result<()> {
        let Some(Block::Branch { other, end }) = self.blocks.pop() else {
            return Err(Error::ControlFlow);
        };
        let build = &mut self.emit.build;
        build.emit(op::BRANCH, &[end]);
        if let Some(other) = other {
            build.label(other);
            build.emit(op::BRANCH, &[end]);
        }
        build.label(end);
        Ok(())
    }

    fn begin_loop(&mut self, row: Value, counts: bool) {
        let left = self.variable(Kind::Signed, 1);
        let count = self.part(row, 0);
        self.set(left, count);
        let counter = counts.then(|| {
            let register = self.register(File::Loop, 0);
            let outside = self.get(register);
            let first = self.part(row, 1);
            self.set(register, first);
            (outside, self.part(row, 2))
        });
        let build = &mut self.emit.build;
        let [head, test, body, next, end] = [(); 5].map(|()| build.id());
        build.emit(op::BRANCH, &[head]);
        build.label(head);
        build.emit(op::LOOP_MERGE, &[end, next, 0]);
        build.emit(op::BRANCH, &[test]);
        build.label(test);
        let count = self.get(left);
        let zero = self.emit.signed_number(0);
        let goes_on = self
            .emit
            .compute(op::S_GREATER_THAN, Kind::Bool, 1, &[count.id, zero]);
        let build = &mut self.emit.build;
        build.emit(op::BRANCH_CONDITIONAL, &[goes_on.id, body, end]);
        build.label(body);
        self.blocks.push(Block::Loop {
            head,
            next,
            end,
            left,
            counter,
        });
    }

    fn end_loop(&mut self) -> Result<()> {
        let Some(Block::Loop {
            head,
            next,
            end,
            left,
            counter,
        }) = self.blocks.pop()
        else {
            return Err(Error::ControlFlow);
        };
        self.emit.build.emit(op::BRANCH, &[next]);
        self.emit.build.label(next);
        let one = self.emit.signed_number(1);
        let count = self.get(left);
        let count = self
            .emit
            .compute(op::I_SUB, Kind::Signed, 1, &[count.id, one]);
        self.set(left, count);
        let register = self.register(File::Loop, 0);
        if let Some((_, step)) = counter {
            let value = self.get(register);
            let value = self
                .emit
                .compute(op::I_ADD, Kind::Signed, 1, &[value.id, step.id]);
            self.set(register, value);
        }
        self.emit.build.emit(op::BRANCH, &[head]);
        self.emit.build.label(end);
        if let Some((outside, _)) = counter {
            self.set(register, outside);
        }
        Ok(())
    }

    fn loop_end(&self) -> Result<Id> {
        let ends = self.blocks.iter().rev().find_map(|block| match block {
            Block::Loop { end, .. } => Some(*end),
            Block::Branch { .. } => None,
        });
        ends.ok_or(Error::ControlFlow)
    }

    fn leave_loop(&mut self) -> Result<()> {
        let end = self.loop_end()?;
        let build = &mut self.emit.build;
        let after = build.id();
        build.emit(op::BRANCH, &[end]);
        build.label(after);
        Ok(())
    }

    fn leave_if(&mut self, holds: Value) -> Result<()> {
        let end = self.loop_end()?;
        let build = &mut self.emit.build;
        let (leaves, after) = (build.id(), build.id());
        build.emit(op::SELECTION_MERGE, &[after, 0]);
        build.emit(op::BRANCH_CONDITIONAL, &[holds.id, leaves, after]);
        build.label(leaves);
        build.emit(op::BRANCH, &[end]);
        build.label(after);
        Ok(())
    }
}
