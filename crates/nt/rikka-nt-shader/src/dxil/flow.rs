use std::collections::{BTreeMap, BTreeSet};

use super::module::{BlockId, Function, Operation, ValueId};
use crate::{Error, Result};

#[derive(Debug)]
pub(super) enum Piece {
    Code(BlockId),
    Edge(BlockId, BlockId),
    Skippable {
        label: BlockId,
        body: Vec<Self>,
    },
    Repeat {
        header: BlockId,
        body: Vec<Self>,
    },
    Fork {
        condition: ValueId,
        arms: [Vec<Self>; 2],
    },
    Switch {
        on: ValueId,
        arms: Vec<(Vec<ValueId>, Vec<Self>)>,
        default: Vec<Self>,
    },
    Leave(BlockId),
    Again(BlockId),
    Return(Option<ValueId>),
    Unreachable,
}

pub(super) fn targets(function: &Function, block: BlockId) -> Vec<BlockId> {
    let last = function.blocks[block as usize]
        .last()
        .map(|instruction| &instruction.operation);
    let mut found = match last {
        Some(Operation::Branch(target)) => vec![*target],
        Some(Operation::Fork { targets, .. }) => targets.to_vec(),
        Some(Operation::Switch { default, cases, .. }) => {
            let mut all = vec![*default];
            all.extend(cases.iter().map(|(_, target)| *target));
            all
        }
        _ => Vec::new(),
    };
    let mut seen = BTreeSet::new();
    found.retain(|target| seen.insert(*target));
    found
}

struct Graph<'a> {
    function: &'a Function,
    order: BTreeMap<BlockId, usize>,
    blocks: Vec<BlockId>,
    above: Vec<usize>,
    loops: BTreeMap<usize, BTreeSet<usize>>,
    behind: BTreeMap<usize, Vec<usize>>,
    behind_loops: BTreeMap<usize, Vec<usize>>,
    placed: BTreeSet<usize>,
}

pub(super) fn nest(function: &Function) -> Result<Vec<Piece>> {
    let mut graph = Graph::new(function);
    graph.find_loops()?;
    graph.place();
    graph.tree(0)
}

impl<'a> Graph<'a> {
    fn new(function: &'a Function) -> Self {
        let mut postorder = Vec::new();
        let mut seen = BTreeSet::from([0]);
        let mut stack = vec![(0, targets(function, 0))];
        while let Some((block, left)) = stack.last_mut() {
            if let Some(next) = left.pop() {
                if seen.insert(next) {
                    stack.push((next, targets(function, next)));
                }
            } else {
                postorder.push(*block);
                stack.pop();
            }
        }
        postorder.reverse();
        let order = postorder
            .iter()
            .enumerate()
            .map(|(place, block)| (*block, place))
            .collect();
        let mut graph = Self {
            function,
            order,
            blocks: postorder,
            above: Vec::new(),
            loops: BTreeMap::new(),
            behind: BTreeMap::new(),
            behind_loops: BTreeMap::new(),
            placed: BTreeSet::new(),
        };
        graph.above = graph.dominators();
        graph
    }

    fn next(&self, place: usize) -> Vec<usize> {
        targets(self.function, self.blocks[place])
            .iter()
            .map(|target| self.order[target])
            .collect()
    }

    fn sources(&self) -> Vec<Vec<usize>> {
        let mut sources = vec![Vec::new(); self.blocks.len()];
        for place in 0..self.blocks.len() {
            for next in self.next(place) {
                sources[next].push(place);
            }
        }
        sources
    }

    fn dominators(&self) -> Vec<usize> {
        const UNKNOWN: usize = usize::MAX;
        let sources = self.sources();
        let mut above = vec![UNKNOWN; self.blocks.len()];
        above[0] = 0;
        let mut has_changed = true;
        while has_changed {
            has_changed = false;
            for place in 1..self.blocks.len() {
                let mut found = UNKNOWN;
                for &source in &sources[place] {
                    if above[source] == UNKNOWN {
                        continue;
                    }
                    if found == UNKNOWN {
                        found = source;
                        continue;
                    }
                    let mut other = source;
                    while other != found {
                        while other > found {
                            other = above[other];
                        }
                        while found > other {
                            found = above[found];
                        }
                    }
                }
                if above[place] != found {
                    above[place] = found;
                    has_changed = true;
                }
            }
        }
        above
    }

    fn dominates(&self, upper: usize, mut lower: usize) -> bool {
        while lower > upper {
            lower = self.above[lower];
        }
        lower == upper
    }

    fn find_loops(&mut self) -> Result<()> {
        let sources = self.sources();
        for (header, from) in sources.iter().enumerate() {
            for &latch in from.iter().filter(|source| **source >= header) {
                if !self.dominates(header, latch) {
                    return Err(Error::ControlFlow);
                }
                let members = self
                    .loops
                    .entry(header)
                    .or_insert_with(|| BTreeSet::from([header]));
                let mut left = vec![latch];
                while let Some(place) = left.pop() {
                    if members.insert(place) {
                        left.extend(&sources[place]);
                    }
                }
            }
        }
        Ok(())
    }

    fn place(&mut self) {
        let sources = self.sources();
        for (place, from) in sources.iter().enumerate().skip(1) {
            let above = self.above[place];
            let outermost = self
                .loops
                .iter()
                .find(|(_, members)| members.contains(&above) && !members.contains(&place))
                .map(|(header, _)| *header);
            if let Some(header) = outermost {
                self.behind_loops.entry(header).or_default().push(place);
                self.placed.insert(place);
            } else if from.iter().filter(|source| **source < place).count() > 1 {
                self.behind.entry(above).or_default().push(place);
                self.placed.insert(place);
            }
        }
    }

    fn tree(&self, place: usize) -> Result<Vec<Piece>> {
        let mut code = vec![Piece::Code(self.blocks[place])];
        self.end(place, &mut code)?;
        code = self.put_behind(code, self.behind.get(&place))?;
        if self.loops.contains_key(&place) {
            let repeat = Piece::Repeat {
                header: self.blocks[place],
                body: code,
            };
            code = self.put_behind(vec![repeat], self.behind_loops.get(&place))?;
        }
        Ok(code)
    }

    fn put_behind(&self, mut code: Vec<Piece>, places: Option<&Vec<usize>>) -> Result<Vec<Piece>> {
        for &place in places.into_iter().flatten() {
            let label = self.blocks[place];
            let mut all = vec![Piece::Skippable { label, body: code }];
            all.extend(self.tree(place)?);
            code = all;
        }
        Ok(code)
    }

    fn go(&self, from: usize, to: BlockId) -> Result<Vec<Piece>> {
        let place = self.order[&to];
        let mut code = vec![Piece::Edge(self.blocks[from], to)];
        if place <= from {
            code.push(Piece::Again(to));
        } else if self.placed.contains(&place) {
            code.push(Piece::Leave(to));
        } else {
            code.extend(self.tree(place)?);
        }
        Ok(code)
    }

    fn end(&self, place: usize, code: &mut Vec<Piece>) -> Result<()> {
        let block = &self.function.blocks[self.blocks[place] as usize];
        let last = block.last().ok_or(Error::Damaged("block"))?;
        match &last.operation {
            Operation::Return(value) => code.push(Piece::Return(*value)),
            Operation::Branch(target) => code.extend(self.go(place, *target)?),
            Operation::Fork { targets, .. } if targets[0] == targets[1] => {
                code.extend(self.go(place, targets[0])?);
            }
            Operation::Fork { condition, targets } => code.push(Piece::Fork {
                condition: *condition,
                arms: [self.go(place, targets[0])?, self.go(place, targets[1])?],
            }),
            Operation::Switch { on, default, cases } => {
                let mut arms: Vec<(BlockId, Vec<ValueId>)> = Vec::new();
                for (value, target) in cases.iter().filter(|(_, target)| target != default) {
                    match arms.iter_mut().find(|(known, _)| known == target) {
                        Some((_, values)) => values.push(*value),
                        None => arms.push((*target, vec![*value])),
                    }
                }
                code.push(Piece::Switch {
                    on: *on,
                    arms: arms
                        .into_iter()
                        .map(|(target, values)| Ok((values, self.go(place, target)?)))
                        .collect::<Result<_>>()?,
                    default: self.go(place, *default)?,
                });
            }
            _ => code.push(Piece::Unreachable),
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(super) struct Exits {
    pub(super) early: BTreeSet<BlockId>,
    pub(super) returns_early: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Label {
    Block(BlockId),
    Again(BlockId),
    End,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Around {
    pub(super) ends: Vec<Label>,
    pub(super) after_loop: Vec<Label>,
}

impl Exits {
    pub(super) fn find(code: &[Piece]) -> Self {
        let mut exits = Self::default();
        let around = Around {
            ends: vec![Label::End],
            after_loop: Vec::new(),
        };
        exits.look(code, &around);
        exits
    }

    fn jump(&mut self, label: Label, around: &Around) {
        if around.ends.contains(&label) || around.after_loop.contains(&label) {
            return;
        }
        match label {
            Label::Block(block) => {
                self.early.insert(block);
            }
            Label::End => self.returns_early = true,
            Label::Again(_) => {}
        }
    }

    fn look(&mut self, code: &[Piece], around: &Around) {
        for (index, piece) in code.iter().enumerate() {
            let is_last = index + 1 == code.len();
            let here = around.at(is_last);
            match piece {
                Piece::Skippable { label, body } => {
                    let inside = Around {
                        ends: vec![Label::Block(*label)],
                        after_loop: around.after_loop.clone(),
                    };
                    self.look(body, &inside);
                }
                Piece::Repeat { header, body } => {
                    let inside = Around {
                        ends: vec![Label::Again(*header)],
                        after_loop: here.ends,
                    };
                    self.look(body, &inside);
                }
                Piece::Fork { arms, .. } => {
                    for arm in arms {
                        self.look(arm, &here);
                    }
                }
                Piece::Switch { arms, default, .. } => {
                    for (_, arm) in arms {
                        self.look(arm, &here);
                    }
                    self.look(default, &here);
                }
                Piece::Leave(block) => self.jump(Label::Block(*block), &here),
                Piece::Return(_) => self.jump(Label::End, &here),
                Piece::Again(_) | Piece::Code(_) | Piece::Edge(..) | Piece::Unreachable => {}
            }
        }
    }
}

impl Around {
    pub(super) fn at(&self, is_last: bool) -> Self {
        Self {
            ends: if is_last {
                self.ends.clone()
            } else {
                Vec::new()
            },
            after_loop: self.after_loop.clone(),
        }
    }
}
