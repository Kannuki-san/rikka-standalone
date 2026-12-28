use super::opcode::Opcode;
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Register {
    Temporary,
    Input,
    Output,
    IndexableTemporary,
    Immediate,
    ImmediateWide,
    Sampler,
    Resource,
    ConstantBuffer,
    ImmediateConstantBuffer,
    Label,
    PrimitiveId,
    Depth,
    Null,
    CoverageOut,
    Stream,
    ControlPointId,
    ForkInstanceId,
    JoinInstanceId,
    InputControlPoint,
    OutputControlPoint,
    PatchConstant,
    DomainPoint,
    UnorderedView,
    GroupShared,
    ThreadId,
    ThreadGroupId,
    ThreadIdInGroup,
    CoverageIn,
    ThreadIndexInGroup,
    GeometryInstanceId,
    DepthGreaterEqual,
    DepthLessEqual,
    InnerCoverage,
}

impl Register {
    fn from_number(number: u32) -> Result<Self> {
        Ok(match number {
            0 => Self::Temporary,
            1 => Self::Input,
            2 => Self::Output,
            3 => Self::IndexableTemporary,
            4 => Self::Immediate,
            5 => Self::ImmediateWide,
            6 => Self::Sampler,
            7 => Self::Resource,
            8 => Self::ConstantBuffer,
            9 => Self::ImmediateConstantBuffer,
            10 => Self::Label,
            11 => Self::PrimitiveId,
            12 => Self::Depth,
            13 | 14 => Self::Null,
            15 => Self::CoverageOut,
            16 => Self::Stream,
            22 => Self::ControlPointId,
            23 => Self::ForkInstanceId,
            24 => Self::JoinInstanceId,
            25 => Self::InputControlPoint,
            26 => Self::OutputControlPoint,
            27 => Self::PatchConstant,
            28 => Self::DomainPoint,
            30 => Self::UnorderedView,
            31 => Self::GroupShared,
            32 => Self::ThreadId,
            33 => Self::ThreadGroupId,
            34 => Self::ThreadIdInGroup,
            35 => Self::CoverageIn,
            36 => Self::ThreadIndexInGroup,
            37 => Self::GeometryInstanceId,
            38 => Self::DepthGreaterEqual,
            39 => Self::DepthLessEqual,
            42 => Self::InnerCoverage,
            number => return Err(Error::UnsupportedOperand(number.to_string())),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Index {
    pub(crate) base: u32,
    pub(crate) relative: Option<Box<Operand>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Operand {
    pub(crate) register: Register,
    pub(crate) indices: Vec<Index>,
    pub(crate) mask: u8,
    pub(crate) swizzle: [u8; 4],
    pub(crate) is_scalar: bool,
    pub(crate) is_negated: bool,
    pub(crate) is_absolute: bool,
    pub(crate) values: [u32; 4],
}

impl Operand {
    pub(crate) fn number(&self) -> u32 {
        self.indices.first().map_or(0, |index| index.base)
    }

    pub(crate) fn last_number(&self) -> u32 {
        self.indices.last().map_or(0, |index| index.base)
    }

    pub(crate) fn spread(&self, place: usize) -> Self {
        Self {
            swizzle: [self.swizzle[place]; 4],
            ..self.clone()
        }
    }

    pub(crate) fn places(&self) -> Vec<usize> {
        (0..4).filter(|place| self.mask & 1 << place != 0).collect()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Instruction<'a> {
    pub(crate) opcode: Opcode,
    pub(crate) control: u32,
    pub(crate) offsets: [i32; 3],
    pub(crate) resource_kind: Option<(u32, u32)>,
    pub(crate) operands: Vec<Operand>,
    pub(crate) rest: &'a [u32],
}

impl Instruction<'_> {
    pub(crate) fn saturates(&self) -> bool {
        self.control & 1 << 13 != 0
    }

    pub(crate) fn tests_nonzero(&self) -> bool {
        self.control & 1 << 18 != 0
    }

    pub(crate) fn is_precise(&self) -> bool {
        self.control >> 19 & 0xf != 0
    }

    pub(crate) fn field(&self, bits: u32) -> u32 {
        self.control >> 11 & ((1 << bits) - 1)
    }
}

pub(crate) struct Program<'a> {
    pub(crate) kind: u32,
    pub(crate) version: (u32, u32),
    tokens: &'a [u32],
}

struct Reader<'a> {
    tokens: &'a [u32],
    at: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<u32> {
        let token = *self.tokens.get(self.at).ok_or(Error::Truncated)?;
        self.at += 1;
        Ok(token)
    }

    fn operand(&mut self) -> Result<Operand> {
        const IS_EXTENDED: u32 = 1 << 31;
        let token = self.next()?;
        let register = Register::from_number(token >> 12 & 0xff)?;
        let (mut mask, mut swizzle, mut is_scalar) = (0xf, [0, 1, 2, 3], false);
        match token & 3 {
            0 => mask = 0,
            1 => {
                (mask, swizzle, is_scalar) = (1, [0; 4], true);
            }
            _ => match token >> 2 & 3 {
                0 => mask = (token >> 4 & 0xf) as u8,
                1 => swizzle = [4, 6, 8, 10].map(|shift| (token >> shift & 3) as u8),
                _ => {
                    swizzle = [(token >> 4 & 3) as u8; 4];
                    is_scalar = true;
                }
            },
        }
        let (mut is_negated, mut is_absolute) = (false, false);
        let mut is_extended = token & IS_EXTENDED != 0;
        while is_extended {
            let more = self.next()?;
            if more & 0x3f == 1 {
                let modifier = more >> 6 & 0xff;
                is_negated = modifier & 1 != 0;
                is_absolute = modifier & 2 != 0;
            }
            is_extended = more & IS_EXTENDED != 0;
        }
        let mut indices = Vec::new();
        for dimension in 0..token >> 20 & 3 {
            let mut index = Index::default();
            let representation = token >> (22 + 3 * dimension) & 7;
            match representation {
                0 | 3 => index.base = self.next()?,
                1 | 4 => {
                    self.next()?;
                    index.base = self.next()?;
                }
                _ => {}
            }
            if representation >= 2 {
                index.relative = Some(Box::new(self.operand()?));
            }
            indices.push(index);
        }
        let mut values = [0; 4];
        match (register, token & 3) {
            (Register::Immediate, 1) => values = [self.next()?; 4],
            (Register::Immediate | Register::ImmediateWide, _) => {
                for value in &mut values {
                    *value = self.next()?;
                }
            }
            _ => {}
        }
        Ok(Operand {
            register,
            indices,
            mask,
            swizzle,
            is_scalar,
            is_negated,
            is_absolute,
            values,
        })
    }
}

fn operand_count(opcode: Opcode) -> usize {
    match opcode {
        Opcode::DclTemps
        | Opcode::DclIndexableTemp
        | Opcode::DclGlobalFlags
        | Opcode::DclGsInputPrimitive
        | Opcode::DclGsOutputPrimitiveTopology
        | Opcode::DclMaxOutputVertexCount
        | Opcode::DclGsInstanceCount
        | Opcode::DclInputControlPointCount
        | Opcode::DclOutputControlPointCount
        | Opcode::DclTessDomain
        | Opcode::DclTessPartitioning
        | Opcode::DclTessOutputPrimitive
        | Opcode::DclHsMaxTessfactor
        | Opcode::DclHsForkPhaseInstanceCount
        | Opcode::DclHsJoinPhaseInstanceCount
        | Opcode::DclThreadGroup
        | Opcode::DclFunctionBody
        | Opcode::DclFunctionTable
        | Opcode::DclInterface
        | Opcode::HsDecls
        | Opcode::HsControlPointPhase
        | Opcode::HsForkPhase
        | Opcode::HsJoinPhase => 0,
        opcode if opcode.is_declaration() => 1,
        _ => usize::MAX,
    }
}

impl<'a> Program<'a> {
    pub(crate) fn read(code: &'a [u32]) -> Result<Self> {
        let [version, len, ..] = code else {
            return Err(Error::Truncated);
        };
        Ok(Self {
            kind: version >> 16,
            version: (version >> 4 & 0xf, version & 0xf),
            tokens: code.get(2..*len as usize).ok_or(Error::Truncated)?,
        })
    }

    pub(crate) fn instructions(&self) -> Result<Vec<Instruction<'a>>> {
        const IS_EXTENDED: u32 = 1 << 31;
        let mut instructions = Vec::new();
        let mut at = 0;
        while at < self.tokens.len() {
            let control = self.tokens[at];
            let number = control & 0x7ff;
            let opcode = Opcode::from_number(number).ok_or(Error::UnknownOperation(number))?;
            let len = if opcode == Opcode::Customdata {
                *self.tokens.get(at + 1).ok_or(Error::Truncated)? as usize
            } else {
                (control >> 24 & 0x7f) as usize
            };
            let tokens = self
                .tokens
                .get(at..at + len.max(1))
                .ok_or(Error::Truncated)?;
            at += tokens.len();
            let mut instruction = Instruction {
                opcode,
                control,
                offsets: [0; 3],
                resource_kind: None,
                operands: Vec::new(),
                rest: &[],
            };
            if opcode == Opcode::Customdata {
                instruction.rest = tokens.get(2..).unwrap_or_default();
                instructions.push(instruction);
                continue;
            }
            let mut reader = Reader { tokens, at: 1 };
            let mut is_extended = control & IS_EXTENDED != 0;
            while is_extended {
                let more = reader.next()?;
                match more & 0x3f {
                    1 => {
                        let offset = |shift: u32| ((more >> shift & 0xf) as i32) << 28 >> 28;
                        instruction.offsets = [offset(9), offset(13), offset(17)];
                    }
                    2 => instruction.resource_kind = Some((more >> 6 & 0x1f, more >> 11 & 0xfff)),
                    _ => {}
                }
                is_extended = more & IS_EXTENDED != 0;
            }
            while reader.at < tokens.len() && instruction.operands.len() < operand_count(opcode) {
                instruction.operands.push(reader.operand()?);
            }
            instruction.rest = &tokens[reader.at..];
            instructions.push(instruction);
        }
        Ok(instructions)
    }
}
