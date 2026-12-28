use std::sync::Arc;

use super::{location_of, unknown};
use crate::{Error, Result};

/// `D3DDECLUSAGE`.
pub mod usage {
    pub const POSITION: u32 = 0;
    pub const WEIGHTS: u32 = 1;
    pub const INDICES: u32 = 2;
    pub const NORMAL: u32 = 3;
    pub const POINT_SIZE: u32 = 4;
    pub const COORDINATES: u32 = 5;
    pub const TANGENT: u32 = 6;
    pub const BINORMAL: u32 = 7;
    pub const TRANSFORMED_POSITION: u32 = 9;
    pub const COLOR: u32 = 10;
    pub const FOG: u32 = 11;
    pub const DEPTH: u32 = 12;
    pub const SAMPLE: u32 = 13;
}

/// What a register of an interface is used for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Semantic {
    pub usage: u32,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum File {
    Temporary,
    Input,
    Constant,
    Address,
    RasterOutput,
    ColorOutput,
    Output,
    Integer,
    TargetOutput,
    DepthOutput,
    Sampler,
    Condition,
    Loop,
    Miscellaneous,
    Label,
    Predicate,
}

impl File {
    fn from_number(number: u32) -> Result<Self> {
        Ok(match number {
            0 | 16 => Self::Temporary,
            1 => Self::Input,
            2 | 11..=13 => Self::Constant,
            3 => Self::Address,
            4 => Self::RasterOutput,
            5 => Self::ColorOutput,
            6 => Self::Output,
            7 => Self::Integer,
            8 => Self::TargetOutput,
            9 => Self::DepthOutput,
            10 => Self::Sampler,
            14 => Self::Condition,
            15 => Self::Loop,
            17 => Self::Miscellaneous,
            18 => Self::Label,
            19 => Self::Predicate,
            number => return Err(unknown(format!("register file {number}"))),
        })
    }
}

pub(super) mod modifier {
    pub(crate) const NEGATED: u8 = 1;
    pub(crate) const BIASED: u8 = 2;
    pub(crate) const BIASED_NEGATED: u8 = 3;
    pub(crate) const SIGNED: u8 = 4;
    pub(crate) const SIGNED_NEGATED: u8 = 5;
    pub(crate) const COMPLEMENT: u8 = 6;
    pub(crate) const DOUBLED: u8 = 7;
    pub(crate) const DOUBLED_NEGATED: u8 = 8;
    pub(crate) const DIVIDED_BY_Z: u8 = 9;
    pub(crate) const DIVIDED_BY_W: u8 = 10;
    pub(crate) const ABSOLUTE: u8 = 11;
    pub(crate) const ABSOLUTE_NEGATED: u8 = 12;
    pub(crate) const NOT: u8 = 13;
}

#[derive(Clone, Debug)]
pub(super) struct Operand {
    pub(super) file: File,
    pub(super) number: u32,
    pub(super) relative: Option<(File, usize)>,
    pub(super) swizzle: [u8; 4],
    pub(super) modifier: u8,
    pub(super) mask: u8,
    pub(super) saturates: bool,
    pub(super) is_centroid: bool,
    pub(super) shift: i32,
}

pub(super) mod op {
    pub(crate) const NOP: u16 = 0;
    pub(crate) const MOV: u16 = 1;
    pub(crate) const ADD: u16 = 2;
    pub(crate) const SUB: u16 = 3;
    pub(crate) const MAD: u16 = 4;
    pub(crate) const MUL: u16 = 5;
    pub(crate) const RCP: u16 = 6;
    pub(crate) const RSQ: u16 = 7;
    pub(crate) const DP3: u16 = 8;
    pub(crate) const DP4: u16 = 9;
    pub(crate) const MIN: u16 = 10;
    pub(crate) const MAX: u16 = 11;
    pub(crate) const SLT: u16 = 12;
    pub(crate) const SGE: u16 = 13;
    pub(crate) const EXP: u16 = 14;
    pub(crate) const LOG: u16 = 15;
    pub(crate) const LIT: u16 = 16;
    pub(crate) const DST: u16 = 17;
    pub(crate) const LRP: u16 = 18;
    pub(crate) const FRC: u16 = 19;
    pub(crate) const M4X4: u16 = 20;
    pub(crate) const M4X3: u16 = 21;
    pub(crate) const M3X4: u16 = 22;
    pub(crate) const M3X3: u16 = 23;
    pub(crate) const M3X2: u16 = 24;
    pub(crate) const CALL: u16 = 25;
    pub(crate) const CALLNZ: u16 = 26;
    pub(crate) const LOOP: u16 = 27;
    pub(crate) const RET: u16 = 28;
    pub(crate) const ENDLOOP: u16 = 29;
    pub(crate) const LABEL: u16 = 30;
    pub(crate) const DCL: u16 = 31;
    pub(crate) const POW: u16 = 32;
    pub(crate) const CRS: u16 = 33;
    pub(crate) const SGN: u16 = 34;
    pub(crate) const ABS: u16 = 35;
    pub(crate) const NRM: u16 = 36;
    pub(crate) const SINCOS: u16 = 37;
    pub(crate) const REP: u16 = 38;
    pub(crate) const ENDREP: u16 = 39;
    pub(crate) const IF: u16 = 40;
    pub(crate) const IFC: u16 = 41;
    pub(crate) const ELSE: u16 = 42;
    pub(crate) const ENDIF: u16 = 43;
    pub(crate) const BREAK: u16 = 44;
    pub(crate) const BREAKC: u16 = 45;
    pub(crate) const MOVA: u16 = 46;
    pub(crate) const DEFB: u16 = 47;
    pub(crate) const DEFI: u16 = 48;
    pub(crate) const TEXCOORD: u16 = 64;
    pub(crate) const TEXKILL: u16 = 65;
    pub(crate) const TEX: u16 = 66;
    pub(crate) const TEXBEM: u16 = 67;
    pub(crate) const TEXBEML: u16 = 68;
    pub(crate) const TEXREG2AR: u16 = 69;
    pub(crate) const TEXREG2GB: u16 = 70;
    pub(crate) const TEXM3X2PAD: u16 = 71;
    pub(crate) const TEXM3X2TEX: u16 = 72;
    pub(crate) const TEXM3X3PAD: u16 = 73;
    pub(crate) const TEXM3X3TEX: u16 = 74;
    pub(crate) const TEXM3X3SPEC: u16 = 76;
    pub(crate) const TEXM3X3VSPEC: u16 = 77;
    pub(crate) const EXPP: u16 = 78;
    pub(crate) const LOGP: u16 = 79;
    pub(crate) const CND: u16 = 80;
    pub(crate) const DEF: u16 = 81;
    pub(crate) const TEXREG2RGB: u16 = 82;
    pub(crate) const TEXDP3TEX: u16 = 83;
    pub(crate) const TEXM3X2DEPTH: u16 = 84;
    pub(crate) const TEXDP3: u16 = 85;
    pub(crate) const TEXM3X3: u16 = 86;
    pub(crate) const TEXDEPTH: u16 = 87;
    pub(crate) const CMP: u16 = 88;
    pub(crate) const BEM: u16 = 89;
    pub(crate) const DP2ADD: u16 = 90;
    pub(crate) const DSX: u16 = 91;
    pub(crate) const DSY: u16 = 92;
    pub(crate) const TEXLDD: u16 = 93;
    pub(crate) const SETP: u16 = 94;
    pub(crate) const TEXLDL: u16 = 95;
    pub(crate) const BREAKP: u16 = 96;
    pub(crate) const PHASE: u16 = 0xfffd;
    pub(crate) const COMMENT: u16 = 0xfffe;
    pub(crate) const END: u16 = 0xffff;
}

#[derive(Clone, Debug)]
pub(super) struct Instruction {
    pub(super) op: u16,
    pub(super) control: u8,
    pub(super) to: Option<Operand>,
    pub(super) predicate: Option<Operand>,
    pub(super) from: Vec<Operand>,
    pub(super) words: Vec<u32>,
}

/// Bytecode, read once.
#[derive(Clone, Debug)]
pub struct Code(Arc<Read>);

#[derive(Debug)]
struct Read {
    tokens: Vec<u32>,
    version: (u32, u32),
    instructions: Vec<Instruction>,
    inputs: Vec<(u32, Semantic)>,
    provided: u32,
    constant_count: u32,
    definitions: Vec<(u32, [u32; 4])>,
}

impl PartialEq for Code {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Code {}

impl std::hash::Hash for Code {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

fn operand_count(op: u16, version: (u32, u32)) -> usize {
    match op {
        op::NOP
        | op::RET
        | op::ENDLOOP
        | op::ENDREP
        | op::ELSE
        | op::ENDIF
        | op::BREAK
        | op::PHASE => 0,
        op::TEX if version == (1, 4) => 2,
        op::TEXCOORD if version == (1, 4) => 2,
        op::TEXCOORD
        | op::TEXKILL
        | op::TEX
        | op::TEXDEPTH
        | op::CALL
        | op::LABEL
        | op::IF
        | op::REP
        | op::BREAKP => 1,
        op::MAD | op::LRP | op::CND | op::CMP | op::DP2ADD => 4,
        op::ADD
        | op::SUB
        | op::MUL
        | op::DP3
        | op::DP4
        | op::MIN
        | op::MAX
        | op::SLT
        | op::SGE
        | op::DST
        | op::M4X4..=op::M3X2
        | op::POW
        | op::CRS
        | op::BEM
        | op::SETP => 3,
        _ => 2,
    }
}

fn has_target(op: u16) -> bool {
    !matches!(
        op,
        op::CALL
            | op::CALLNZ
            | op::LOOP
            | op::LABEL
            | op::REP
            | op::IF
            | op::IFC
            | op::BREAKC
            | op::BREAKP
    )
}

struct Reader<'a> {
    tokens: &'a [u32],
    at: usize,
    version: (u32, u32),
}

impl Reader<'_> {
    fn next(&mut self) -> Result<u32> {
        let token = *self.tokens.get(self.at).ok_or(Error::Truncated)?;
        self.at += 1;
        Ok(token)
    }

    fn operand(&mut self) -> Result<Operand> {
        const IS_RELATIVE: u32 = 1 << 13;
        const BANK: u32 = 2048;
        let token = self.next()?;
        let file = token >> 28 & 7 | token >> 8 & 0x18;
        let bank = match file {
            11 => 1,
            12 => 2,
            13 => 3,
            _ => 0,
        };
        let relative = if token & IS_RELATIVE == 0 {
            None
        } else if self.version.0 >= 2 {
            let index = self.next()?;
            let file = File::from_number(index >> 28 & 7 | index >> 8 & 0x18)?;
            Some((file, (index >> 16 & 3) as usize))
        } else {
            Some((File::Address, 0))
        };
        let shift = (token >> 24 & 0xf) as i32;
        Ok(Operand {
            file: File::from_number(file)?,
            number: (token & 0x7ff) + bank * BANK,
            relative,
            swizzle: std::array::from_fn(|index| (token >> (16 + 2 * index) & 3) as u8),
            modifier: (token >> 24 & 0xf) as u8,
            mask: (token >> 16 & 0xf) as u8,
            saturates: token >> 20 & 1 != 0,
            is_centroid: token >> 22 & 1 != 0,
            shift: if shift >= 8 { shift - 16 } else { shift },
        })
    }

    fn instruction(&mut self) -> Result<Option<Instruction>> {
        const IS_PREDICATED: u32 = 1 << 28;
        loop {
            let token = self.next()?;
            let op = token as u16;
            match op {
                op::END => return Ok(None),
                op::COMMENT => {
                    self.at += (token >> 16 & 0x7fff) as usize;
                    continue;
                }
                _ => {}
            }
            let mut read = Instruction {
                op,
                control: (token >> 16) as u8,
                to: None,
                predicate: None,
                from: Vec::new(),
                words: Vec::new(),
            };
            match op {
                op::DCL => {
                    read.words.push(self.next()?);
                    read.to = Some(self.operand()?);
                }
                op::DEF | op::DEFI => {
                    read.to = Some(self.operand()?);
                    for _ in 0..4 {
                        read.words.push(self.next()?);
                    }
                }
                op::DEFB => {
                    read.to = Some(self.operand()?);
                    read.words.push(self.next()?);
                }
                _ => self.operands(token, &mut read, token & IS_PREDICATED != 0)?,
            }
            return Ok(Some(read));
        }
    }

    fn operands(&mut self, token: u32, read: &mut Instruction, is_predicated: bool) -> Result<()> {
        let end = (self.version.0 >= 2).then(|| self.at + (token >> 24 & 0xf) as usize);
        let count = operand_count(read.op, self.version);
        let mut index = 0;
        while end.map_or(index < count, |end| self.at < end) {
            let operand = self.operand()?;
            if index == 0 && has_target(read.op) {
                read.to = Some(operand);
                if is_predicated {
                    read.predicate = Some(self.operand()?);
                }
            } else {
                read.from.push(operand);
            }
            index += 1;
        }
        Ok(())
    }
}

impl Code {
    /// Reads bytecode.
    ///
    /// # Errors
    ///
    /// Fails when it is damaged.
    pub fn read(tokens: &[u32]) -> Result<Self> {
        let first = *tokens.first().ok_or(Error::Truncated)?;
        let version = (first >> 8 & 0xff, first & 0xff);
        let is_pixel = first >> 16 == 0xffff;
        let mut reader = Reader {
            tokens,
            at: 1,
            version,
        };
        let mut instructions = Vec::new();
        while let Some(instruction) = reader.instruction()? {
            instructions.push(instruction);
        }
        let mut read = Read {
            tokens: tokens[..reader.at].to_vec(),
            version,
            inputs: Vec::new(),
            provided: 0,
            constant_count: 0,
            definitions: Vec::new(),
            instructions,
        };
        for instruction in &read.instructions {
            let Instruction { op, to, words, .. } = instruction;
            match (op, to) {
                (&op::DCL, Some(to)) => {
                    let semantic = semantic_of(words[0]);
                    match to.file {
                        File::Input => read.inputs.push((to.number, semantic)),
                        File::Output if semantic.usage != usage::POSITION || semantic.index > 0 => {
                            read.provided |= 1 << location_of(semantic);
                        }
                        _ => {}
                    }
                    continue;
                }
                (&op::DEF, Some(to)) => {
                    let mut row = [0; 4];
                    row.copy_from_slice(&words[..4]);
                    read.definitions.push((to.number, row));
                    continue;
                }
                _ => {}
            }
            if !is_pixel
                && version.0 < 3
                && let Some(to) = to
            {
                let semantic = match (to.file, to.number) {
                    (File::ColorOutput, index) => Some((usage::COLOR, index)),
                    (File::Output, index) => Some((usage::COORDINATES, index)),
                    (File::RasterOutput, 1) => Some((usage::FOG, 0)),
                    _ => None,
                };
                if let Some((usage, index)) = semantic {
                    read.provided |= 1 << location_of(Semantic { usage, index });
                }
            }
            for operand in &instruction.from {
                if operand.file != File::Constant {
                    continue;
                }
                const ROWS_OF_MATRIX: u32 = 4;
                const ALL: u32 = 256;
                read.constant_count = if operand.relative.is_some() {
                    ALL
                } else {
                    read.constant_count.max(operand.number + ROWS_OF_MATRIX)
                };
            }
        }
        read.constant_count = read.constant_count.min(if is_pixel { 224 } else { 256 });
        Ok(Self(Arc::new(read)))
    }

    #[must_use]
    pub fn tokens(&self) -> &[u32] {
        &self.0.tokens
    }

    #[must_use]
    pub fn version(&self) -> (u32, u32) {
        self.0.version
    }

    /// The input registers and what they are used for.
    #[must_use]
    pub fn inputs(&self) -> &[(u32, Semantic)] {
        &self.0.inputs
    }

    /// How many constants there have to be.
    #[must_use]
    pub fn constant_count(&self) -> u32 {
        self.0.constant_count
    }

    /// Constants the code brings along, which hide those of the program.
    #[must_use]
    pub fn definitions(&self) -> &[(u32, [u32; 4])] {
        &self.0.definitions
    }

    pub(super) fn provided(&self) -> u32 {
        self.0.provided
    }

    pub(super) fn instructions(&self) -> &[Instruction] {
        &self.0.instructions
    }
}

pub(super) fn semantic_of(word: u32) -> Semantic {
    Semantic {
        usage: word & 0x1f,
        index: word >> 16 & 0xf,
    }
}
