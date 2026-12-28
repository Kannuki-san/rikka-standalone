use crate::functions::{self, Function};
use crate::quantity::{Channels, Kind, Quantity};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Push(Quantity),
    Refer(usize),
    Pick(Channels),
    Decide { yes: usize, no: usize },
    Apply(Function, Option<usize>),
}

/// What a formula refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The place of the resource among those of the formula.
    pub source: usize,
    pub property: u32,
    pub kind: Kind,
    /// Whether it means what the formula is for, as it was before.
    pub is_start: bool,
}

impl Reference {
    const LEN: usize = 20;

    fn read(bytes: &[u8]) -> Option<Self> {
        const START: u32 = 1;
        let (words, _) = bytes.as_chunks();
        let word = |index: usize| words.get(index).map(|word| u32::from_le_bytes(*word));
        Some(Self {
            property: word(0)?,
            kind: Kind::of(word(1)?)?,
            is_start: word(3)? == START,
            source: word(4)? as usize,
        })
    }

    pub fn read_all(bytes: &[u8]) -> Vec<Self> {
        let (all, _) = bytes.as_chunks::<{ Self::LEN }>();
        all.iter().filter_map(|bytes| Self::read(bytes)).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Formula(Vec<Step>);

struct Words<'memory>(&'memory [u8]);

impl Words<'_> {
    fn take(&mut self, len: usize) -> Option<&[u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn word(&mut self) -> Option<u32> {
        let bytes = self.take(size_of::<u32>())?;
        bytes.try_into().ok().map(u32::from_le_bytes)
    }
}

impl Formula {
    /// Reads all steps; nothing when one of them is not known.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let steps = steps(&mut Words(bytes));
        if steps.is_none() {
            tracing::warn!(?bytes, "formula is not understood");
        }
        steps.map(Self)
    }

    /// The value of the formula by those it refers to, told by their place.
    pub fn value(&self, mut refer: impl FnMut(usize) -> Option<Quantity>) -> Option<Quantity> {
        let mut stack: Vec<Quantity> = Vec::new();
        run(&self.0, &mut stack, &mut refer)?;
        stack.pop()
    }
}

fn steps(words: &mut Words<'_>) -> Option<Vec<Step>> {
    const REFER: u32 = 9;
    const DECIDE: u32 = 51;
    const PICK: u32 = 101;
    const PICK_OF_MANY: u32 = 102;
    let constant = |code: u32| {
        const CONSTANTS: [Kind; 9] = [
            Kind::Boolean,
            Kind::Scalar,
            Kind::Vector2,
            Kind::Vector3,
            Kind::Vector4,
            Kind::Color,
            Kind::Quaternion,
            Kind::Matrix3x2,
            Kind::Matrix4x4,
        ];
        CONSTANTS.get(code as usize).copied()
    };
    let mut steps = Vec::new();
    while !words.0.is_empty() {
        let code = words.word()?;
        let step = match code {
            REFER => Step::Refer(words.word()? as usize),
            DECIDE => {
                let (yes_len, no_len) = (words.word()? as usize, words.word()? as usize);
                let (yes, no) = (
                    self::steps(&mut Words(words.take(yes_len)?))?,
                    self::steps(&mut Words(words.take(no_len)?))?,
                );
                steps.push(Step::Decide {
                    yes: yes.len(),
                    no: no.len(),
                });
                steps.extend(yes);
                steps.extend(no);
                continue;
            }
            PICK => Step::Pick(Channels::read(words.take(Channels::LEN)?)?),
            PICK_OF_MANY => {
                words.word()?;
                let channels = Channels::read(words.take(Channels::LEN)?);
                words.word()?;
                Step::Pick(channels?)
            }
            _ => match constant(code) {
                Some(kind) => {
                    let len = kind.part_count() * size_of::<f32>();
                    Step::Push(Quantity::read(kind, words.take(len)?))
                }
                None => {
                    let function = Function::of(code)?;
                    let count = if function.has_count() {
                        Some(words.word()? as usize)
                    } else {
                        None
                    };
                    Step::Apply(function, count)
                }
            },
        };
        steps.push(step);
    }
    Some(steps)
}

fn run(
    steps: &[Step],
    stack: &mut Vec<Quantity>,
    refer: &mut impl FnMut(usize) -> Option<Quantity>,
) -> Option<()> {
    let mut rest = steps;
    while let Some((step, following)) = rest.split_first() {
        rest = following;
        match *step {
            Step::Push(value) => stack.push(value),
            Step::Refer(place) => stack.push(refer(place)?),
            Step::Pick(channels) => {
                let value = stack.pop()?;
                stack.push(channels.of(&value));
            }
            Step::Decide { yes, no } => {
                let decision = stack.pop()?.is_true();
                let (for_yes, others) = rest.split_at_checked(yes)?;
                let (for_no, behind) = others.split_at_checked(no)?;
                run(if decision { for_yes } else { for_no }, stack, refer)?;
                rest = behind;
            }
            Step::Apply(function, count) => {
                let count = count.or_else(|| function.arity_on(stack))?;
                let first = stack.len().checked_sub(count)?;
                let value = functions::apply(function, &stack[first..])?;
                stack.truncate(first);
                stack.push(value);
            }
        }
    }
    Some(())
}
