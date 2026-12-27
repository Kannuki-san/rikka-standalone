use super::Translator;
use super::decode::Instruction;
use super::opcode::Opcode;
use crate::Stage;
use crate::emit::values::Kind;
use crate::spirv::{Id, op};
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Main,
    ControlPoint,
    Fork,
    Join,
}

#[derive(Debug)]
pub(super) enum Block {
    If {
        other: Id,
        merge: Id,
        has_else: bool,
    },
    Loop {
        header: Id,
        next: Id,
        merge: Id,
    },
    Switch {
        cases: Vec<(usize, Id)>,
        merge: Id,
    },
}

#[derive(Debug)]
pub(super) struct Return {
    to: Id,
    depth: usize,
}

#[derive(Debug, Default)]
pub(super) struct Phases {
    pub(super) phase_loop: Option<(Id, Id, Id)>,
    pub(super) control_part: Option<Part>,
    pub(super) patch_merge: Option<Id>,
    pub(super) has_control_points: bool,
}

#[derive(Debug)]
pub(super) struct Part {
    header: Id,
    next: Id,
    merge: Id,
}

const NO_CONTROL: u32 = 0;
const SCOPE_WORKGROUP: u32 = 2;
const SCOPE_INVOCATION: u32 = 4;

impl Translator<'_> {
    fn branch(&mut self, to: Id) {
        if self.is_open {
            self.build.emit(op::BRANCH, &[to]);
        }
        self.is_open = false;
    }

    pub(super) fn begin_block(&mut self, label: Id) {
        self.branch(label);
        self.build.label(label);
        self.is_open = true;
    }

    pub(super) fn reopen(&mut self) {
        if !self.is_open {
            let label = self.build.id();
            self.build.label(label);
            self.is_open = true;
        }
    }

    fn only_if(
        &mut self,
        instruction: &Instruction,
        then: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let condition = self.condition(instruction)?;
        let (yes, merge) = (self.build.id(), self.build.id());
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build
            .emit(op::BRANCH_CONDITIONAL, &[condition, yes, merge]);
        self.build.label(yes);
        then(self)?;
        self.branch(merge);
        self.build.label(merge);
        self.is_open = true;
        Ok(())
    }

    fn condition(&mut self, instruction: &Instruction) -> Result<Id> {
        let value = self.load(&instruction.operands[0], &[0], Kind::Unsigned)?;
        let zero = self.number(0);
        let operation = if instruction.tests_nonzero() {
            op::I_NOT_EQUAL
        } else {
            op::I_EQUAL
        };
        Ok(self.compute(operation, Kind::Bool, 1, &[value.id, zero]).id)
    }

    fn innermost_loop(&self) -> Result<(Id, Id)> {
        self.blocks
            .iter()
            .rev()
            .find_map(|block| match block {
                Block::Loop { next, merge, .. } => Some((*next, *merge)),
                _ => None,
            })
            .ok_or(Error::ControlFlow)
    }

    fn innermost_exit(&self) -> Result<Id> {
        self.blocks
            .iter()
            .rev()
            .find_map(|block| match block {
                Block::Loop { merge, .. } | Block::Switch { merge, .. } => Some(*merge),
                Block::If { .. } => None,
            })
            .ok_or(Error::ControlFlow)
    }

    fn leave(&mut self) -> Result<()> {
        if let Some(Return { to, depth }) = self.returns.last() {
            let is_inside = |block: &Block| !matches!(block, Block::If { .. });
            if self.blocks[*depth..].iter().any(is_inside) {
                return Err(Error::Unsupported("return inside of a loop".into()));
            }
            self.branch(*to);
            return Ok(());
        }
        if self.has_ordered_views {
            self.build.emit(op::END_INTERLOCK, &[]);
        }
        self.flush_outputs()?;
        self.build.emit(op::RETURN, &[]);
        self.is_open = false;
        Ok(())
    }

    fn begin_part(&mut self) -> Part {
        let part = Part {
            header: self.build.id(),
            next: self.build.id(),
            merge: self.build.id(),
        };
        let body = self.build.id();
        self.begin_block(part.header);
        self.build
            .emit(op::LOOP_MERGE, &[part.merge, part.next, NO_CONTROL]);
        self.begin_block(body);
        self.returns.push(Return {
            to: part.merge,
            depth: self.blocks.len(),
        });
        part
    }

    fn end_part(&mut self, part: &Part) {
        self.returns.pop();
        self.branch(part.merge);
        self.build.label(part.next);
        self.build.emit(op::BRANCH, &[part.header]);
        self.build.label(part.merge);
        self.is_open = true;
    }

    fn call(&mut self, label: u32, all: &[Instruction]) -> Result<()> {
        const DEEPEST: usize = 32;
        let is_label = |instruction: &Instruction| {
            instruction.opcode == Opcode::Label && instruction.operands[0].number() == label
        };
        let start = all.iter().position(is_label).ok_or(Error::ControlFlow)?;
        if self.returns.len() >= DEEPEST {
            return Err(Error::ControlFlow);
        }
        let part = self.begin_part();
        self.translate_from(start + 1, all)?;
        self.end_part(&part);
        Ok(())
    }

    pub(super) fn control(&mut self, index: usize, all: &[Instruction]) -> Result<bool> {
        let instruction = &all[index];
        let is_end = matches!(
            instruction.opcode,
            Opcode::Else
                | Opcode::Endif
                | Opcode::Endloop
                | Opcode::Endswitch
                | Opcode::Case
                | Opcode::Default
        );
        let is_control = is_end
            || matches!(
                instruction.opcode,
                Opcode::If
                    | Opcode::Loop
                    | Opcode::Switch
                    | Opcode::Break
                    | Opcode::Breakc
                    | Opcode::Continue
                    | Opcode::Continuec
                    | Opcode::Ret
                    | Opcode::Retc
                    | Opcode::Call
                    | Opcode::Callc
                    | Opcode::Discard
                    | Opcode::HsDecls
                    | Opcode::HsControlPointPhase
                    | Opcode::HsForkPhase
                    | Opcode::HsJoinPhase
            );
        if !is_control {
            return Ok(false);
        }
        if !is_end {
            self.reopen();
        }
        match instruction.opcode {
            Opcode::If => {
                let condition = self.condition(instruction)?;
                let [yes, other, merge] = [(); 3].map(|()| self.build.id());
                self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
                self.build
                    .emit(op::BRANCH_CONDITIONAL, &[condition, yes, other]);
                self.build.label(yes);
                self.blocks.push(Block::If {
                    other,
                    merge,
                    has_else: false,
                });
            }
            Opcode::Else => {
                let Some(Block::If {
                    other,
                    merge,
                    has_else,
                }) = self.blocks.last_mut()
                else {
                    return Err(Error::ControlFlow);
                };
                *has_else = true;
                let (other, merge) = (*other, *merge);
                self.branch(merge);
                self.build.label(other);
                self.is_open = true;
            }
            Opcode::Endif => {
                let Some(Block::If {
                    other,
                    merge,
                    has_else,
                }) = self.blocks.pop()
                else {
                    return Err(Error::ControlFlow);
                };
                self.branch(merge);
                if !has_else {
                    self.build.label(other);
                    self.build.emit(op::BRANCH, &[merge]);
                }
                self.build.label(merge);
                self.is_open = true;
            }
            Opcode::Loop => {
                let [header, body, next, merge] = [(); 4].map(|()| self.build.id());
                self.begin_block(header);
                self.build.emit(op::LOOP_MERGE, &[merge, next, NO_CONTROL]);
                self.begin_block(body);
                self.blocks.push(Block::Loop {
                    header,
                    next,
                    merge,
                });
            }
            Opcode::Endloop => {
                let Some(Block::Loop {
                    header,
                    next,
                    merge,
                }) = self.blocks.pop()
                else {
                    return Err(Error::ControlFlow);
                };
                self.branch(next);
                self.build.label(next);
                self.build.emit(op::BRANCH, &[header]);
                self.build.label(merge);
                self.is_open = true;
            }
            Opcode::Break => {
                let exit = self.innermost_exit()?;
                self.branch(exit);
            }
            Opcode::Breakc => {
                let exit = self.innermost_exit()?;
                self.only_if(instruction, |this| {
                    this.branch(exit);
                    Ok(())
                })?;
            }
            Opcode::Continue => {
                let (next, _) = self.innermost_loop()?;
                self.branch(next);
            }
            Opcode::Continuec => {
                let (next, _) = self.innermost_loop()?;
                self.only_if(instruction, |this| {
                    this.branch(next);
                    Ok(())
                })?;
            }
            Opcode::Switch => self.begin_switch(index, all)?,
            Opcode::Case | Opcode::Default => {
                let Some(Block::Switch { cases, .. }) = self.blocks.last() else {
                    return Err(Error::ControlFlow);
                };
                let label = cases
                    .iter()
                    .find(|(at, _)| *at == index)
                    .map(|(_, label)| *label)
                    .ok_or(Error::ControlFlow)?;
                self.begin_block(label);
            }
            Opcode::Endswitch => {
                let Some(Block::Switch { merge, .. }) = self.blocks.pop() else {
                    return Err(Error::ControlFlow);
                };
                self.begin_block(merge);
            }
            Opcode::Ret => self.leave()?,
            Opcode::Retc => self.only_if(instruction, Self::leave)?,
            Opcode::Call => self.call(instruction.operands[0].number(), all)?,
            Opcode::Callc => {
                let label = instruction.operands[1].number();
                self.only_if(instruction, |this| this.call(label, all))?;
            }
            Opcode::Discard => self.only_if(instruction, |this| {
                this.build.capability(crate::spirv::capability::DEMOTE);
                this.build.emit(op::DEMOTE, &[]);
                Ok(())
            })?,
            _ => self.begin_phase(instruction.opcode, index, all)?,
        }
        Ok(true)
    }

    fn begin_switch(&mut self, index: usize, all: &[Instruction]) -> Result<()> {
        let selector = self.load(&all[index].operands[0], &[0], Kind::Unsigned)?;
        let merge = self.build.id();
        let mut cases = Vec::new();
        let mut targets = Vec::new();
        let mut default = merge;
        let mut depth = 0;
        for (at, instruction) in all.iter().enumerate().skip(index + 1) {
            match instruction.opcode {
                Opcode::Switch => depth += 1,
                Opcode::Endswitch if depth == 0 => break,
                Opcode::Endswitch => depth -= 1,
                Opcode::Case if depth == 0 => {
                    let label = self.build.id();
                    cases.push((at, label));
                    targets.extend([instruction.operands[0].values[0], label]);
                }
                Opcode::Default if depth == 0 => {
                    default = self.build.id();
                    cases.push((at, default));
                }
                _ => {}
            }
        }
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        let mut operands = vec![selector.id, default];
        operands.extend(targets);
        self.build.emit(op::SWITCH, &operands);
        self.is_open = false;
        self.blocks.push(Block::Switch { cases, merge });
        Ok(())
    }

    fn begin_phase(&mut self, opcode: Opcode, index: usize, all: &[Instruction]) -> Result<()> {
        self.end_phase()?;
        self.phase = match opcode {
            Opcode::HsControlPointPhase => Phase::ControlPoint,
            Opcode::HsForkPhase => Phase::Fork,
            Opcode::HsJoinPhase => Phase::Join,
            _ => return Ok(()),
        };
        if self.phase == Phase::ControlPoint {
            self.phases.control_part = Some(self.begin_part());
            return Ok(());
        }
        self.begin_patch()?;
        let count = all[index + 1..]
            .iter()
            .take_while(|instruction| instruction.opcode.is_declaration())
            .find(|instruction| {
                matches!(
                    instruction.opcode,
                    Opcode::DclHsForkPhaseInstanceCount | Opcode::DclHsJoinPhaseInstanceCount
                )
            })
            .and_then(|instruction| instruction.rest.first().copied())
            .unwrap_or(1);
        let [header, body, next, merge] = [(); 4].map(|()| self.build.id());
        let instance = self.ports.phase_instance;
        let zero = self.number(0);
        self.build.emit(op::STORE, &[instance, zero]);
        self.begin_block(header);
        let current = self.load_pointer(instance, Kind::Unsigned, 1);
        let count = self.number(count);
        let goes_on = self.compute(op::U_LESS_THAN, Kind::Bool, 1, &[current.id, count]);
        self.build.emit(op::LOOP_MERGE, &[merge, next, NO_CONTROL]);
        self.build
            .emit(op::BRANCH_CONDITIONAL, &[goes_on.id, body, merge]);
        self.build.label(body);
        self.phases.phase_loop = Some((header, next, merge));
        self.returns.push(Return {
            to: next,
            depth: self.blocks.len(),
        });
        Ok(())
    }

    fn begin_patch(&mut self) -> Result<()> {
        if self.phases.patch_merge.is_some() {
            return Ok(());
        }
        if !self.phases.has_control_points {
            self.pass_control_points()?;
        }
        let [workgroup, invocation, none] =
            [SCOPE_WORKGROUP, SCOPE_INVOCATION, 0].map(|number| self.number(number));
        self.build
            .emit(op::CONTROL_BARRIER, &[workgroup, invocation, none]);
        let name = crate::spirv::built_in::INVOCATION_ID;
        let variable = self.built_in_input(name, Kind::Unsigned, 1);
        let current = self.load_pointer(variable, Kind::Unsigned, 1);
        let is_first = self.compute(op::I_EQUAL, Kind::Bool, 1, &[current.id, none]);
        let (yes, merge) = (self.build.id(), self.build.id());
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build
            .emit(op::BRANCH_CONDITIONAL, &[is_first.id, yes, merge]);
        self.build.label(yes);
        self.phases.patch_merge = Some(merge);
        Ok(())
    }

    fn end_phase(&mut self) -> Result<()> {
        match self.phase {
            Phase::ControlPoint => {
                if let Some(part) = self.phases.control_part.take() {
                    self.end_part(&part);
                }
                self.phases.has_control_points = true;
                self.flush_outputs()?;
            }
            Phase::Fork | Phase::Join => {
                if let Some((header, next, merge)) = self.phases.phase_loop.take() {
                    self.returns.pop();
                    self.begin_block(next);
                    let instance = self.ports.phase_instance;
                    let current = self.load_pointer(instance, Kind::Unsigned, 1);
                    let one = self.number(1);
                    let current = self.compute(op::I_ADD, Kind::Unsigned, 1, &[current.id, one]);
                    self.build.emit(op::STORE, &[instance, current.id]);
                    self.build.emit(op::BRANCH, &[header]);
                    self.build.label(merge);
                    self.is_open = true;
                }
            }
            Phase::Main => {}
        }
        Ok(())
    }

    pub(super) fn finish_phases(&mut self) -> Result<()> {
        if self.stage == Stage::Hull {
            self.reopen();
            self.end_phase()?;
            self.begin_patch()?;
            self.flush_patch()?;
            if let Some(merge) = self.phases.patch_merge {
                self.begin_block(merge);
            }
        } else if self.is_open {
            self.flush_outputs()?;
        }
        if self.is_open {
            self.build.emit(op::RETURN, &[]);
            self.is_open = false;
        }
        Ok(())
    }
}
