use super::Emitter;
use super::values::{Kind, Value};
use crate::spirv::{Id, capability, math, op, storage};
use crate::{Error, Result};

mod shape {
    pub(crate) const LINE: u32 = 0;
    pub(crate) const PLANE: u32 = 1;
    pub(crate) const SPACE: u32 = 2;
    pub(crate) const CUBE: u32 = 3;
    pub(crate) const BUFFER: u32 = 5;
}

pub(crate) const FORMAT_UNKNOWN: u32 = 0;
#[derive(Clone, Copy, Debug)]
pub(crate) struct Texture {
    pub(crate) kind: Kind,
    pub(crate) image: Id,
    shape: u32,
    pub(crate) is_array: bool,
    pub(crate) is_multisampled: bool,
}

impl Texture {
    pub(crate) fn is_buffer(&self) -> bool {
        self.shape == shape::BUFFER
    }

    pub(crate) fn is_cube(&self) -> bool {
        self.shape == shape::CUBE
    }

    pub(crate) fn plain_coordinates(&self) -> usize {
        match self.shape {
            shape::LINE | shape::BUFFER => 1,
            shape::PLANE => 2,
            _ => 3,
        }
    }

    pub(crate) fn coordinates(&self) -> usize {
        self.plain_coordinates() + usize::from(self.is_array)
    }

    pub(crate) fn size_len(&self) -> usize {
        let plain = if self.is_cube() {
            2
        } else {
            self.plain_coordinates()
        };
        plain + usize::from(self.is_array)
    }
}

pub(crate) mod extra {
    pub(crate) const BIAS: u32 = 0x1;
    pub(crate) const LEVEL: u32 = 0x2;
    pub(crate) const GRADIENTS: u32 = 0x4;
    pub(crate) const CONSTANT_OFFSET: u32 = 0x8;
    pub(crate) const OFFSET: u32 = 0x10;
    pub(crate) const SAMPLE: u32 = 0x40;
    pub(crate) const MIN_LEVEL: u32 = 0x80;
}

#[derive(Default)]
pub(crate) struct Extras {
    pub(crate) marks: u32,
    values: Vec<Id>,
}

impl Extras {
    pub(crate) fn add(&mut self, mark: u32, values: &[Id]) {
        self.marks |= mark;
        self.values.extend(values);
    }

    pub(crate) fn append(self, operands: &mut Vec<Id>) {
        if self.marks != 0 {
            operands.push(self.marks);
            operands.extend(self.values);
        }
    }
}

impl Emitter<'_> {
    pub(crate) fn texture_kind(
        &mut self,
        dimension: u32,
        kind: Kind,
        format: Option<u32>,
    ) -> Result<Texture> {
        let is_storage = format.is_some();
        let (shape, is_array, is_multisampled) = match dimension {
            1 => (shape::BUFFER, false, false),
            2 => (shape::LINE, false, false),
            3 => (shape::PLANE, false, false),
            4 => (shape::PLANE, false, true),
            5 => (shape::SPACE, false, false),
            6 => (shape::CUBE, false, false),
            7 => (shape::LINE, true, false),
            8 => (shape::PLANE, true, false),
            9 => (shape::PLANE, true, true),
            10 => (shape::CUBE, true, false),
            dimension => {
                return Err(Error::Unsupported(format!("texture shape {dimension}")));
            }
        };
        let needed = match (shape, is_storage) {
            (shape::LINE, false) => Some(capability::SAMPLED_1D),
            (shape::LINE, true) => Some(capability::IMAGE_1D),
            (shape::BUFFER, false) => Some(capability::SAMPLED_BUFFER),
            (shape::BUFFER, true) => Some(capability::IMAGE_BUFFER),
            (shape::CUBE, false) if is_array => Some(capability::SAMPLED_CUBE_ARRAY),
            (shape::CUBE, true) if is_array => Some(capability::IMAGE_CUBE_ARRAY),
            _ => None,
        };
        if let Some(needed) = needed {
            self.build.capability(needed);
        }
        if is_storage && is_multisampled {
            self.build.capability(capability::STORAGE_MULTISAMPLED);
            if is_array {
                self.build.capability(capability::IMAGE_ARRAY_MULTISAMPLED);
            }
        }
        let sampled = self.kind(kind, 1);
        let image = self.build.kind(
            op::TYPE_IMAGE,
            &[
                sampled,
                shape,
                0,
                is_array.into(),
                is_multisampled.into(),
                if is_storage { 2 } else { 1 },
                format.unwrap_or(FORMAT_UNKNOWN),
            ],
        );
        Ok(Texture {
            kind,
            image,
            shape,
            is_array,
            is_multisampled,
        })
    }

    pub(crate) fn sample_place(&mut self, count: Value, sample: Value) -> Value {
        const PATTERN: [[i8; 2]; 31] = [
            [0, 0],
            [4, 4],
            [-4, -4],
            [-2, -6],
            [6, -2],
            [-6, 2],
            [2, 6],
            [1, -3],
            [-1, 3],
            [5, 1],
            [-3, -5],
            [-5, 5],
            [-7, -1],
            [3, 7],
            [7, -7],
            [1, 1],
            [-1, -3],
            [-3, 2],
            [4, -1],
            [-5, -2],
            [2, 5],
            [5, 3],
            [3, -5],
            [-2, 6],
            [0, -7],
            [-4, -6],
            [-6, 4],
            [-8, 0],
            [7, -4],
            [6, 7],
            [-7, -8],
        ];
        let positions: Vec<Id> = PATTERN
            .iter()
            .map(|[x, y]| {
                let place = |part: i8| (f32::from(part) / 16.0).to_bits();
                self.constants(Kind::Float, &[place(*x), place(*y)]).id
            })
            .collect();
        let (pair, len) = (self.float(2), self.number(PATTERN.len() as u32));
        let array = self.build.kind(op::TYPE_ARRAY, &[pair, len]);
        let table = self
            .build
            .constant(op::CONSTANT_COMPOSITE, array, &positions);
        let variable = self.build.local(array);
        self.build.emit(op::STORE, &[variable, table]);
        let one = self.number(1);
        let start = self.compute(op::I_SUB, Kind::Unsigned, 1, &[count.id, one]);
        let index = self.compute(op::I_ADD, Kind::Unsigned, 1, &[start.id, sample.id]);
        let last = self.number(PATTERN.len() as u32 - 1);
        let index = self.mathematics(math::U_MIN, Kind::Unsigned, 1, &[index.id, last]);
        let at = self.chain(storage::FUNCTION, pair, variable, &[index.id]);
        self.load_pointer(at, Kind::Float, 2)
    }
}
