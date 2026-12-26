use super::Emitter;
use crate::Stage;
use crate::spirv::{Id, op};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Float,
    Unsigned,
    Signed,
    Bool,
    Double,
    Half,
    Short,
    Long,
}

impl Kind {
    pub(crate) fn bits(self) -> u32 {
        match self {
            Self::Float | Self::Unsigned | Self::Signed => 32,
            Self::Double | Self::Long => 64,
            Self::Half | Self::Short => 16,
            Self::Bool => 1,
        }
    }

    pub(crate) fn is_real(self) -> bool {
        matches!(self, Self::Float | Self::Double | Self::Half)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Value {
    pub(crate) id: Id,
    pub(crate) kind: Kind,
    pub(crate) count: usize,
}

impl Emitter<'_> {
    pub(crate) fn kind(&mut self, kind: Kind, count: usize) -> Id {
        let scalar = match kind {
            Kind::Float => self.build.kind(op::TYPE_FLOAT, &[32]),
            Kind::Unsigned => self.build.kind(op::TYPE_INT, &[32, 0]),
            Kind::Signed => self.build.kind(op::TYPE_INT, &[32, 1]),
            Kind::Bool => self.build.kind(op::TYPE_BOOL, &[]),
            Kind::Double => {
                self.build.capability(crate::spirv::capability::FLOAT64);
                self.build.kind(op::TYPE_FLOAT, &[64])
            }
            Kind::Half => {
                self.build.capability(crate::spirv::capability::FLOAT16);
                self.build.kind(op::TYPE_FLOAT, &[16])
            }
            Kind::Short => {
                self.build.capability(crate::spirv::capability::INT16);
                self.build.kind(op::TYPE_INT, &[16, 0])
            }
            Kind::Long => {
                self.build.capability(crate::spirv::capability::INT64);
                self.build.kind(op::TYPE_INT, &[64, 0])
            }
        };
        match count {
            1 => scalar,
            count => self.build.kind(op::TYPE_VECTOR, &[scalar, count as u32]),
        }
    }

    pub(crate) fn number(&mut self, value: u32) -> Id {
        let kind = self.unsigned(1);
        self.build.constant(op::CONSTANT, kind, &[value])
    }

    pub(crate) fn signed_number(&mut self, value: i32) -> Id {
        let kind = self.kind(Kind::Signed, 1);
        self.build.constant(op::CONSTANT, kind, &[value as u32])
    }

    pub(crate) fn real(&mut self, value: f32) -> Id {
        let kind = self.float(1);
        self.build.constant(op::CONSTANT, kind, &[value.to_bits()])
    }

    pub(crate) fn wide_constant(&mut self, kind: Kind, bits: u64) -> Id {
        let whole = self.kind(kind, 1);
        match kind {
            Kind::Bool if bits & 1 != 0 => self.build.constant(op::CONSTANT_TRUE, whole, &[]),
            Kind::Bool => self.build.constant(op::CONSTANT_FALSE, whole, &[]),
            Kind::Double | Kind::Long => {
                let words = [bits as u32, (bits >> 32) as u32];
                self.build.constant(op::CONSTANT, whole, &words)
            }
            Kind::Half | Kind::Short => {
                self.build
                    .constant(op::CONSTANT, whole, &[bits as u32 & 0xffff])
            }
            _ => self.build.constant(op::CONSTANT, whole, &[bits as u32]),
        }
    }

    pub(crate) fn constant(&mut self, kind: Kind, count: usize, bits: u32) -> Value {
        self.constants(kind, &vec![bits; count])
    }

    pub(crate) fn constants(&mut self, kind: Kind, bits: &[u32]) -> Value {
        let scalar = self.kind(kind, 1);
        let parts: Vec<Id> = bits
            .iter()
            .map(|bits| self.build.constant(op::CONSTANT, scalar, &[*bits]))
            .collect();
        let id = if let [one] = parts[..] {
            one
        } else {
            let vector = self.kind(kind, parts.len());
            self.build.constant(op::CONSTANT_COMPOSITE, vector, &parts)
        };
        Value {
            id,
            kind,
            count: bits.len(),
        }
    }

    pub(crate) fn compute(
        &mut self,
        operation: u16,
        kind: Kind,
        count: usize,
        operands: &[Id],
    ) -> Value {
        let result = self.kind(kind, count);
        Value {
            id: self.build.value(operation, result, operands),
            kind,
            count,
        }
    }

    pub(crate) fn mathematics(
        &mut self,
        function: u32,
        kind: Kind,
        count: usize,
        operands: &[Id],
    ) -> Value {
        let result = self.kind(kind, count);
        Value {
            id: self.build.mathematics(function, result, operands),
            kind,
            count,
        }
    }

    pub(crate) fn cast(&mut self, value: Value, kind: Kind) -> Value {
        if value.kind == kind {
            return value;
        }
        self.compute(op::BITCAST, kind, value.count, &[value.id])
    }

    pub(crate) fn pick(&mut self, value: Value, places: &[usize]) -> Value {
        if value.count == 1 {
            return self.spread(value, places.len());
        }
        if places.len() == value.count && places.iter().enumerate().all(|(at, from)| at == *from) {
            return value;
        }
        if let [place] = *places {
            return self.compute(
                op::COMPOSITE_EXTRACT,
                value.kind,
                1,
                &[value.id, place as u32],
            );
        }
        let mut operands = vec![value.id, value.id];
        operands.extend(places.iter().map(|place| *place as u32));
        self.compute(op::VECTOR_SHUFFLE, value.kind, places.len(), &operands)
    }

    pub(crate) fn spread(&mut self, value: Value, count: usize) -> Value {
        if value.count == count {
            return value;
        }
        let parts = vec![value.id; count];
        self.compute(op::COMPOSITE_CONSTRUCT, value.kind, count, &parts)
    }

    pub(crate) fn join(&mut self, parts: &[Value]) -> Value {
        if let [one] = parts {
            return *one;
        }
        let count = parts.iter().map(|part| part.count).sum();
        let ids: Vec<Id> = parts.iter().map(|part| part.id).collect();
        self.compute(op::COMPOSITE_CONSTRUCT, parts[0].kind, count, &ids)
    }

    pub(crate) fn load_pointer(&mut self, pointer: Id, kind: Kind, count: usize) -> Value {
        self.compute(op::LOAD, kind, count, &[pointer])
    }

    pub(crate) fn chain(&mut self, class: u32, kind: Id, base: Id, indices: &[Id]) -> Id {
        let pointer = self.build.kind(op::TYPE_POINTER, &[class, kind]);
        let mut operands = vec![base];
        operands.extend(indices);
        self.build.value(op::ACCESS_CHAIN, pointer, &operands)
    }

    pub(crate) fn mask(&mut self, condition: Value) -> Value {
        let all = self.constant(Kind::Unsigned, condition.count, u32::MAX).id;
        let none = self.constant(Kind::Unsigned, condition.count, 0).id;
        self.compute(
            op::SELECT,
            Kind::Unsigned,
            condition.count,
            &[condition.id, all, none],
        )
    }

    pub(crate) fn is_nonzero(&mut self, value: Value) -> Value {
        let value = self.cast(value, Kind::Unsigned);
        let zero = self.constant(Kind::Unsigned, value.count, 0).id;
        self.compute(op::I_NOT_EQUAL, Kind::Bool, value.count, &[value.id, zero])
    }

    pub(crate) fn is_pixel(&self) -> bool {
        self.stage == Stage::Pixel
    }

    pub(crate) fn float(&mut self, count: usize) -> Id {
        self.kind(Kind::Float, count)
    }

    pub(crate) fn unsigned(&mut self, count: usize) -> Id {
        self.kind(Kind::Unsigned, count)
    }
}
