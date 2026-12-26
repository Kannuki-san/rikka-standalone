use std::collections::{BTreeMap, BTreeSet};

use super::Lowering;
use super::flow::{Around, Exits, Label, Piece};
use super::memory::Place;
use super::module::{BlockId, Constant, Definition, Function, Module, Operation, Type, ValueId};
use crate::emit::values::Kind;
use crate::spirv::{Id, op};
use crate::{Error, Result};

#[derive(Debug)]
pub(super) enum Construct {
    Loop {
        header: BlockId,
        next: Id,
        merge: Id,
        after: Vec<Label>,
        pending: Vec<Label>,
    },
    Switch {
        merge: Id,
        after: Vec<Label>,
        pending: Vec<Label>,
    },
}

impl Construct {
    fn pending(self) -> Vec<Label> {
        match self {
            Self::Loop { pending, .. } | Self::Switch { pending, .. } => pending,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Position {
    nests: Vec<u32>,
    at: u32,
}

impl Position {
    fn comes_before(&self, other: &Self) -> bool {
        self.at <= other.at
            && self
                .nests
                .last()
                .is_none_or(|nest| other.nests.contains(nest))
    }
}

#[derive(Clone, Debug)]
pub(super) enum Argument {
    Parts(Vec<Id>),
    Place(Place),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Query {
    pub(super) variable: Id,
    pub(super) flags: u32,
    pub(super) greatest: Id,
}

#[derive(Debug, Default)]
pub(super) struct Frame {
    exits: Exits,
    positions: BTreeMap<BlockId, Position>,
    current: BlockId,
    pub(super) constructs: Vec<Construct>,
    phis: BTreeMap<(ValueId, u32), Id>,
    made: BTreeMap<(ValueId, u32), Id>,
    pub(super) arguments: Vec<Argument>,
    pub(super) returned: Vec<Id>,
    pub(super) queries: BTreeMap<ValueId, Query>,
    pub(super) allocated: BTreeMap<ValueId, Id>,
    kept: BTreeMap<(ValueId, u32), Id>,
    needs_keeping: BTreeSet<(ValueId, u32)>,
    selector: Option<Id>,
    used: BTreeMap<ValueId, u32>,
    pub(super) is_entry: bool,
}

struct Positions<'a> {
    exits: &'a Exits,
    found: BTreeMap<BlockId, Position>,
    nests: Vec<u32>,
    next_nest: u32,
    at: u32,
}

impl Positions<'_> {
    fn inside(&mut self, code: &[Piece]) {
        self.next_nest += 1;
        self.nests.push(self.next_nest);
        self.look(code);
        self.nests.pop();
    }

    fn look(&mut self, code: &[Piece]) {
        for piece in code {
            match piece {
                Piece::Code(block) => {
                    self.at += 1;
                    let position = Position {
                        nests: self.nests.clone(),
                        at: self.at,
                    };
                    self.found.insert(*block, position);
                }
                Piece::Skippable { label, body } if self.exits.early.contains(label) => {
                    self.inside(body);
                }
                Piece::Skippable { body, .. } => self.look(body),
                Piece::Repeat { body, .. } => self.inside(body),
                Piece::Fork { arms, .. } => {
                    for arm in arms {
                        self.inside(arm);
                    }
                }
                Piece::Switch { arms, default, .. } => {
                    for (_, arm) in arms {
                        self.inside(arm);
                    }
                    self.inside(default);
                }
                _ => {}
            }
        }
    }
}

impl Frame {
    pub(super) fn new(
        module: &Module,
        function: &Function,
        code: &[Piece],
        is_entry: bool,
    ) -> Self {
        let exits = Exits::find(code);
        let mut positions = Positions {
            exits: &exits,
            found: BTreeMap::new(),
            nests: Vec::new(),
            next_nest: 0,
            at: 0,
        };
        positions.look(code);
        let positions = positions.found;
        let mut frame = Self {
            exits,
            positions,
            is_entry,
            ..Self::default()
        };
        frame.find_kept(module, function);
        frame
    }

    fn reaches(&self, from: BlockId, to: BlockId) -> bool {
        match (self.positions.get(&from), self.positions.get(&to)) {
            (Some(from), Some(to)) => from.comes_before(to),
            _ => false,
        }
    }

    fn find_kept(&mut self, module: &Module, function: &Function) {
        let mut found = BTreeSet::new();
        for (block, instructions) in (0u32..).zip(&function.blocks) {
            if !self.positions.contains_key(&block) {
                continue;
            }
            for instruction in instructions {
                if let Operation::Extract { from, index } = instruction.operation {
                    *self.used.entry(from).or_default() |= 1 << index;
                    continue;
                }
                let mut look = |value: ValueId, user: BlockId| {
                    for (value, part) in sources(module, function, value) {
                        let Definition::Instruction { block: made, .. } =
                            function.values[value as usize].definition
                        else {
                            continue;
                        };
                        if made != user && !self.reaches(made, user) {
                            found.insert((value, part));
                        }
                    }
                };
                if let Operation::Phi(incoming) = &instruction.operation {
                    for (value, from) in incoming {
                        look(*value, *from);
                    }
                } else {
                    for value in operands(&instruction.operation) {
                        look(value, block);
                    }
                }
            }
        }
        self.needs_keeping = found;
    }
}

pub(super) fn source(function: &Function, mut value: ValueId) -> (ValueId, u32) {
    let mut part = 0;
    loop {
        match operation(function, value) {
            Some(Operation::Extract { from, index }) => (value, part) = (*from, *index),
            Some(Operation::ExtractElement { from, index }) => {
                let Some(index) = fixed_place(function, *index) else {
                    break;
                };
                (value, part) = (*from, index);
            }
            _ => break,
        }
    }
    (value, part)
}

pub(super) fn fixed_place(function: &Function, index: ValueId) -> Option<u32> {
    match &function.values.get(index as usize)?.definition {
        Definition::Constant(Constant::Integer(place)) => Some(*place as u32),
        Definition::Constant(Constant::Null) => Some(0),
        _ => None,
    }
}

pub(super) fn operation(function: &Function, value: ValueId) -> Option<&Operation> {
    match function.values.get(value as usize)?.definition {
        Definition::Instruction { block, index } => {
            Some(&function.blocks[block as usize][index as usize].operation)
        }
        _ => None,
    }
}

fn sources(module: &Module, function: &Function, value: ValueId) -> Vec<(ValueId, u32)> {
    let mut found = Vec::new();
    let mut left = vec![value];
    while let Some(value) = left.pop() {
        let kind = function.values[value as usize].kind;
        let (value, part) = source(function, value);
        match operation(function, value) {
            Some(Operation::Element { base, indices }) => {
                left.push(*base);
                left.extend(indices);
            }
            Some(Operation::Call { arguments, .. }) if super::is_handle(function, value) => {
                left.extend(arguments);
            }
            Some(Operation::Allocate(_)) => {}
            Some(Operation::Load(at)) if matches!(module.kind(kind), Type::Struct { .. }) => {
                left.push(*at);
            }
            _ if matches!(module.kind(kind), Type::Vector { .. } | Type::Struct { .. }) => {
                found.extend((0..module.part_count(kind)).map(|part| (value, part)));
            }
            _ => found.push((value, part)),
        }
    }
    found
}

fn operands(operation: &Operation) -> Vec<ValueId> {
    match operation {
        Operation::Binary { operands, .. } | Operation::Compare { operands, .. } => {
            operands.to_vec()
        }
        Operation::Cast { operand, .. } => vec![*operand],
        Operation::Select {
            condition,
            operands: [first, second],
        } => vec![*condition, *first, *second],
        Operation::Load(at) => vec![*at],
        Operation::Store { to, value } => vec![*to, *value],
        Operation::ExtractElement { from, index } => vec![*from, *index],
        Operation::Insert { into, value, .. } => vec![*into, *value],
        Operation::InsertElement { into, value, index } => vec![*into, *value, *index],
        Operation::Shuffle { operands, .. } => operands.to_vec(),
        Operation::Call { arguments, .. } => arguments.clone(),
        Operation::Atomic { at, value, .. } => vec![*at, *value],
        Operation::CompareExchange {
            at,
            expected,
            value,
        } => vec![*at, *expected, *value],
        Operation::Return(value) => value.iter().copied().collect(),
        Operation::Fork { condition, .. } => vec![*condition],
        Operation::Switch { on, .. } => vec![*on],
        Operation::Phi(_)
        | Operation::Element { .. }
        | Operation::Extract { .. }
        | Operation::Allocate(_)
        | Operation::Fence
        | Operation::Branch(_)
        | Operation::Unreachable => Vec::new(),
    }
}

const NO_CONTROL: u32 = 0;

fn number_of(label: Label) -> u32 {
    match label {
        Label::Block(block) => block * 2 + 1,
        Label::Again(block) => block * 2 + 2,
        Label::End => u32::MAX,
    }
}

impl Lowering<'_> {
    pub(super) fn label(&mut self, label: Id) {
        self.build.label(label);
        self.is_open = true;
    }

    pub(super) fn branch(&mut self, to: Id) {
        if self.is_open {
            self.build.emit(op::BRANCH, &[to]);
        }
        self.is_open = false;
    }

    pub(super) fn close(&mut self, operation: u16) {
        self.build.emit(operation, &[]);
        self.end();
    }

    pub(super) fn end(&mut self) {
        self.is_open = false;
    }

    pub(super) fn body(&mut self, code: &[Piece]) -> Result<()> {
        let around = Around {
            ends: vec![Label::End],
            after_loop: Vec::new(),
        };
        if self.frame.is_entry || !self.frame.exits.returns_early {
            return self.pieces(code, &around);
        }
        self.breakable(code, &around, Label::End)
    }

    fn breakable(&mut self, code: &[Piece], around: &Around, label: Label) -> Result<()> {
        let (start, merge) = (self.build.id(), self.build.id());
        let zero = self.number(0);
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build.emit(op::SWITCH, &[zero, start]);
        self.label(start);
        self.frame.constructs.push(Construct::Switch {
            merge,
            after: vec![label],
            pending: Vec::new(),
        });
        let inside = Around {
            ends: vec![label],
            after_loop: around.after_loop.clone(),
        };
        self.pieces(code, &inside)?;
        self.branch(merge);
        self.leave_construct(merge, &[label])
    }

    fn leave_construct(&mut self, merge: Id, ends: &[Label]) -> Result<()> {
        let construct = self.frame.constructs.pop().ok_or(Error::ControlFlow)?;
        self.label(merge);
        for label in construct.pending() {
            if ends.contains(&label) {
                continue;
            }
            let selector = self.selector();
            let chosen = self.load_pointer(selector, Kind::Unsigned, 1);
            let number = self.number(number_of(label));
            let is_wanted = self.compute(op::I_EQUAL, Kind::Bool, 1, &[chosen.id, number]);
            let (go, stay) = (self.build.id(), self.build.id());
            self.build.emit(op::SELECTION_MERGE, &[stay, NO_CONTROL]);
            self.build
                .emit(op::BRANCH_CONDITIONAL, &[is_wanted.id, go, stay]);
            self.label(go);
            self.jump(label, &[], true)?;
            self.label(stay);
        }
        Ok(())
    }

    fn selector(&mut self) -> Id {
        if let Some(known) = self.frame.selector {
            return known;
        }
        let whole = self.unsigned(1);
        let none = self.number(0);
        let variable = self.build.local_with(whole, Some(none));
        self.frame.selector = Some(variable);
        variable
    }

    fn jump(&mut self, label: Label, ends: &[Label], has_selected: bool) -> Result<()> {
        if !self.is_open || ends.contains(&label) {
            return Ok(());
        }
        let mut crossed = None;
        let mut direct = None;
        for (index, construct) in self.frame.constructs.iter().enumerate().rev() {
            match construct {
                Construct::Loop {
                    header,
                    next,
                    merge,
                    after,
                    ..
                } => {
                    if label == Label::Again(*header) {
                        direct = Some(*next);
                    } else if after.contains(&label) {
                        direct = Some(*merge);
                    } else {
                        crossed = Some(index);
                    }
                    break;
                }
                Construct::Switch { merge, after, .. } => {
                    if after.contains(&label) {
                        if crossed.is_none() {
                            direct = Some(*merge);
                        }
                        break;
                    }
                    crossed.get_or_insert(index);
                }
            }
        }
        if let Some(target) = direct {
            if has_selected {
                let (selector, none) = (self.selector(), self.number(0));
                self.build.emit(op::STORE, &[selector, none]);
            }
            self.branch(target);
            return Ok(());
        }
        let index = crossed.ok_or(Error::ControlFlow)?;
        let selector = self.selector();
        let number = self.number(number_of(label));
        self.build.emit(op::STORE, &[selector, number]);
        let (Construct::Loop { merge, pending, .. } | Construct::Switch { merge, pending, .. }) =
            &mut self.frame.constructs[index];
        if !pending.contains(&label) {
            pending.push(label);
        }
        let merge = *merge;
        self.branch(merge);
        Ok(())
    }

    fn is_nothing(&self, code: &[Piece], ends: &[Label]) -> bool {
        code.iter().all(|piece| match piece {
            Piece::Edge(_, to) => {
                let first = self.function.blocks[*to as usize].first();
                !first.is_some_and(|first| matches!(first.operation, Operation::Phi(_)))
            }
            Piece::Leave(block) => ends.contains(&Label::Block(*block)),
            Piece::Again(block) => ends.contains(&Label::Again(*block)),
            _ => false,
        })
    }

    fn pieces(&mut self, code: &[Piece], around: &Around) -> Result<()> {
        for (index, piece) in code.iter().enumerate() {
            if !self.is_open {
                break;
            }
            let here = around.at(index + 1 == code.len());
            self.piece(piece, &here)?;
        }
        Ok(())
    }

    fn piece(&mut self, piece: &Piece, here: &Around) -> Result<()> {
        match piece {
            Piece::Code(block) => self.block(*block),
            Piece::Edge(from, to) => self.edge(*from, *to),
            Piece::Skippable { label, body } => {
                let label = Label::Block(*label);
                if let Label::Block(block) = label
                    && self.frame.exits.early.contains(&block)
                {
                    return self.breakable(body, here, label);
                }
                let inside = Around {
                    ends: vec![label],
                    after_loop: here.after_loop.clone(),
                };
                self.pieces(body, &inside)
            }
            Piece::Repeat { header, body } => self.repeat(*header, body, here),
            Piece::Fork { condition, arms } => {
                let condition = self.value(*condition)?;
                self.fork(condition, arms, here)
            }
            Piece::Switch { on, arms, default } => self.switch(*on, arms, default, here),
            Piece::Leave(block) => self.jump(Label::Block(*block), &here.ends, false),
            Piece::Again(block) => self.jump(Label::Again(*block), &here.ends, false),
            Piece::Return(_) if self.frame.is_entry => {
                self.finish_entry()?;
                self.close(op::RETURN);
                Ok(())
            }
            Piece::Return(value) => {
                if let Some(value) = value {
                    for (part, id) in self.parts(*value)?.into_iter().enumerate() {
                        let variable = match self.frame.returned.get(part) {
                            Some(known) => *known,
                            None => {
                                let kind = self.kind_of_part((*value, part as u32));
                                let kind = self.kind(kind, 1);
                                let variable = self.build.local(kind);
                                self.frame.returned.push(variable);
                                variable
                            }
                        };
                        self.build.emit(op::STORE, &[variable, id]);
                    }
                }
                self.jump(Label::End, &here.ends, false)
            }
            Piece::Unreachable => {
                self.close(op::UNREACHABLE);
                Ok(())
            }
        }
    }

    fn repeat(&mut self, header: BlockId, body: &[Piece], here: &Around) -> Result<()> {
        let [start, first, next, merge] = std::array::from_fn(|_| self.build.id());
        self.branch(start);
        self.label(start);
        self.build.emit(op::LOOP_MERGE, &[merge, next, NO_CONTROL]);
        self.branch(first);
        self.label(first);
        self.frame.constructs.push(Construct::Loop {
            header,
            next,
            merge,
            after: here.ends.clone(),
            pending: Vec::new(),
        });
        let inside = Around {
            ends: vec![Label::Again(header)],
            after_loop: here.ends.clone(),
        };
        self.pieces(body, &inside)?;
        self.branch(next);
        self.label(next);
        self.branch(start);
        self.leave_construct(merge, &here.ends)
    }

    fn fork(&mut self, condition: Id, arms: &[Vec<Piece>; 2], here: &Around) -> Result<()> {
        let merge = self.build.id();
        let is_empty = [0, 1].map(|arm| self.is_nothing(&arms[arm], &here.ends));
        if is_empty == [true; 2] {
            return Ok(());
        }
        let starts = is_empty.map(|is_empty| if is_empty { merge } else { self.build.id() });
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build
            .emit(op::BRANCH_CONDITIONAL, &[condition, starts[0], starts[1]]);
        let mut goes_on = false;
        for ((arm, start), is_empty) in arms.iter().zip(starts).zip(is_empty) {
            if is_empty {
                goes_on = true;
                continue;
            }
            self.label(start);
            self.pieces(arm, here)?;
            goes_on |= self.is_open;
            self.branch(merge);
        }
        self.label(merge);
        if !goes_on {
            self.close(op::UNREACHABLE);
        }
        Ok(())
    }

    fn switch(
        &mut self,
        on: ValueId,
        arms: &[(Vec<ValueId>, Vec<Piece>)],
        default: &[Piece],
        here: &Around,
    ) -> Result<()> {
        let merge = self.build.id();
        let on = self.value(on)?;
        let other = self.build.id();
        let mut operands = vec![on, other];
        let mut starts = Vec::new();
        for (cases, _) in arms {
            let start = self.build.id();
            starts.push(start);
            for case in cases {
                let number = self.constant_number(*case).unwrap_or_default();
                operands.push(number as u32);
                if self.kind_of(*case) == Kind::Long {
                    operands.push((number >> 32) as u32);
                }
                operands.push(start);
            }
        }
        self.build.emit(op::SELECTION_MERGE, &[merge, NO_CONTROL]);
        self.build.emit(op::SWITCH, &operands);
        self.frame.constructs.push(Construct::Switch {
            merge,
            after: here.ends.clone(),
            pending: Vec::new(),
        });
        let all = arms.iter().map(|(_, arm)| arm.as_slice()).chain([default]);
        for (arm, start) in all.zip(starts.into_iter().chain([other])) {
            self.label(start);
            self.pieces(arm, here)?;
            self.branch(merge);
        }
        self.leave_construct(merge, &here.ends)
    }

    fn edge(&mut self, from: BlockId, to: BlockId) -> Result<()> {
        let function = self.function;
        let mut stores = Vec::new();
        for instruction in &function.blocks[to as usize] {
            let (Operation::Phi(incoming), Some(result)) =
                (&instruction.operation, instruction.result)
            else {
                break;
            };
            let Some((value, _)) = incoming.iter().find(|(_, block)| *block == from) else {
                continue;
            };
            if self.is_undefined(*value) {
                continue;
            }
            self.frame.current = from;
            for (part, id) in (0u32..).zip(self.parts(*value)?) {
                stores.push((self.phi_variable((result, part)), id));
            }
        }
        for (variable, value) in stores {
            self.build.emit(op::STORE, &[variable, value]);
        }
        Ok(())
    }

    fn phi_variable(&mut self, phi: (ValueId, u32)) -> Id {
        if let Some(known) = self.frame.phis.get(&phi) {
            return *known;
        }
        let kind = self.kind_of_part(phi);
        let kind = self.kind(kind, 1);
        let variable = self.build.local(kind);
        self.frame.phis.insert(phi, variable);
        variable
    }

    fn block(&mut self, block: BlockId) -> Result<()> {
        self.frame.current = block;
        let function = self.function;
        for instruction in &function.blocks[block as usize] {
            let ends = matches!(
                instruction.operation,
                Operation::Return(_)
                    | Operation::Branch(_)
                    | Operation::Fork { .. }
                    | Operation::Switch { .. }
                    | Operation::Unreachable
            );
            if ends {
                break;
            }
            if let (Operation::Phi(_), Some(result)) = (&instruction.operation, instruction.result)
            {
                for part in 0..self.part_count(result) {
                    let variable = self.phi_variable((result, part));
                    let kind = self.kind_of_part((result, part));
                    let value = self.load_pointer(variable, kind, 1);
                    self.define_part((result, part), value.id);
                }
                continue;
            }
            self.instruction(instruction)?;
        }
        Ok(())
    }

    pub(super) fn define(&mut self, value: ValueId, parts: &[Id]) {
        for (part, id) in (0u32..).zip(parts) {
            self.define_part((value, part), *id);
        }
    }

    pub(super) fn define_part(&mut self, key: (ValueId, u32), id: Id) {
        self.frame.made.insert(key, id);
        if self.frame.needs_keeping.contains(&key) {
            let variable = self.kept_variable(key);
            self.build.emit(op::STORE, &[variable, id]);
        }
    }

    pub(super) fn used_parts(&self, value: ValueId) -> u32 {
        self.frame.used.get(&value).copied().unwrap_or_default()
    }

    fn kept_variable(&mut self, key: (ValueId, u32)) -> Id {
        if let Some(known) = self.frame.kept.get(&key) {
            return *known;
        }
        let kind = self.kind_of_part(key);
        let kind = self.kind(kind, 1);
        let variable = self.build.local(kind);
        self.frame.kept.insert(key, variable);
        variable
    }

    pub(super) fn made(&mut self, key: (ValueId, u32)) -> Result<Id> {
        let Definition::Instruction { block, .. } = self.function.values[key.0 as usize].definition
        else {
            return Err(Error::Damaged("value"));
        };
        let current = self.frame.current;
        if block == current || self.frame.reaches(block, current) {
            return self
                .frame
                .made
                .get(&key)
                .copied()
                .ok_or(Error::Damaged("order of values"));
        }
        let variable = self.kept_variable(key);
        let kind = self.kind_of_part(key);
        Ok(self.load_pointer(variable, kind, 1).id)
    }
}
