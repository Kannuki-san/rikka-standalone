#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Boolean,
    Scalar,
    Vector2,
    Vector3,
    Vector4,
    Color,
    Quaternion,
    Matrix3x2,
    Matrix4x4,
}

impl Kind {
    /// By its number among the types of `dcomp.dll`, whose upper digits are
    /// how many numbers there are.
    pub fn of(number: u32) -> Option<Self> {
        Some(match number {
            0x11 => Self::Boolean,
            0x12 => Self::Scalar,
            0x23 => Self::Vector2,
            0x34 => Self::Vector3,
            0x45 => Self::Vector4,
            0x46 => Self::Color,
            0x47 => Self::Quaternion,
            0x68 => Self::Matrix3x2,
            0x109 => Self::Matrix4x4,
            _ => return None,
        })
    }

    pub const fn part_count(self) -> usize {
        match self {
            Self::Boolean | Self::Scalar => 1,
            Self::Vector2 => 2,
            Self::Vector3 => 3,
            Self::Vector4 | Self::Color | Self::Quaternion => 4,
            Self::Matrix3x2 => 6,
            Self::Matrix4x4 => 16,
        }
    }

    /// The usual kind of so many numbers.
    pub const fn of_len(len: usize) -> Self {
        match len {
            1 => Self::Scalar,
            2 => Self::Vector2,
            3 => Self::Vector3,
            4 => Self::Vector4,
            6 => Self::Matrix3x2,
            _ => Self::Matrix4x4,
        }
    }
}

const MOST_PARTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quantity {
    kind: Kind,
    parts: [f32; MOST_PARTS],
}

impl Quantity {
    /// Of as many parts as there are; those that are missing are zero.
    pub fn new(kind: Kind, given: &[f32]) -> Self {
        let mut parts = [0.0; MOST_PARTS];
        let len = given.len().min(kind.part_count());
        parts[..len].copy_from_slice(&given[..len]);
        Self { kind, parts }
    }

    pub fn scalar(value: f32) -> Self {
        Self::new(Kind::Scalar, &[value])
    }

    pub fn boolean(value: bool) -> Self {
        Self::new(Kind::Boolean, &[f32::from(u8::from(value))])
    }

    pub fn read(kind: Kind, bytes: &[u8]) -> Self {
        if kind == Kind::Boolean {
            return Self::boolean(bytes.first().is_some_and(|byte| *byte != 0));
        }
        let (numbers, _) = bytes.as_chunks();
        let numbers: Vec<f32> = numbers
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        Self::new(kind, &numbers)
    }

    /// As [`Self::read`] reads it.
    pub fn to_bytes(self) -> Vec<u8> {
        if self.kind == Kind::Boolean {
            return vec![u8::from(self.is_true())];
        }
        let parts = self.parts().iter();
        parts.flat_map(|part| part.to_le_bytes()).collect()
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn parts(&self) -> &[f32] {
        &self.parts[..self.kind.part_count()]
    }

    fn parts_mut(&mut self) -> &mut [f32] {
        &mut self.parts[..self.kind.part_count()]
    }

    /// The first parts, whatever kind it is.
    pub fn first<const LEN: usize>(&self) -> [f32; LEN] {
        std::array::from_fn(|index| self.parts.get(index).copied().unwrap_or(0.0))
    }

    pub fn is_true(&self) -> bool {
        self.parts[0] != 0.0
    }

    pub fn map(mut self, change: impl Fn(f32) -> f32) -> Self {
        for part in self.parts_mut() {
            *part = change(*part);
        }
        self
    }

    pub fn zip(mut self, other: &Self, join: impl Fn(f32, f32) -> f32) -> Self {
        for (part, other) in self.parts_mut().iter_mut().zip(other.parts) {
            *part = join(*part, other);
        }
        self
    }

    pub fn length(&self) -> f32 {
        let squares: f32 = self.parts().iter().map(|part| part * part).sum();
        squares.sqrt()
    }

    pub fn normalized(self) -> Self {
        let length = self.length();
        if length > 0.0 {
            self.map(|part| part / length)
        } else {
            self
        }
    }

    /// What lies between two values, 0 being this one and 1 the other.
    pub fn mixed(self, other: &Self, share: f32) -> Self {
        match self.kind {
            Kind::Boolean => {
                if share < 1.0 {
                    self
                } else {
                    *other
                }
            }
            Kind::Quaternion => self.turned_towards(other, share),
            Kind::Color => {
                let share = share.clamp(0.0, 1.0);
                self.zip(other, |from, to| from + (to - from) * share)
            }
            _ => self.zip(other, |from, to| from + (to - from) * share),
        }
    }

    fn turned_towards(self, other: &Self, share: f32) -> Self {
        const NEARLY_SAME: f32 = 0.9999;
        let product: f32 = self
            .parts()
            .iter()
            .zip(other.parts())
            .map(|(one, other)| one * other)
            .sum();
        let sign = if product < 0.0 { -1.0 } else { 1.0 };
        let product = product.abs();
        let (own, others) = if product > NEARLY_SAME {
            (1.0 - share, share * sign)
        } else {
            let angle = product.acos();
            let whole = angle.sin();
            (
                ((1.0 - share) * angle).sin() / whole,
                (share * angle).sin() / whole * sign,
            )
        };
        self.zip(other, |one, other| one * own + other * others)
            .normalized()
    }

    /// Between two colors by their hue, saturation and lightness.
    pub fn mixed_by_hue(self, other: &Self, share: f32) -> Self {
        let share = share.clamp(0.0, 1.0);
        let ([r, g, b, alpha], [other_r, other_g, other_b, other_alpha]) =
            (self.first(), other.first());
        let (from, to) = (hue_of([r, g, b]), hue_of([other_r, other_g, other_b]));
        let between = |from: f32, to: f32| from + (to - from) * share;
        let mut way = to[0] - from[0];
        if way > 0.5 {
            way -= 1.0;
        } else if way < -0.5 {
            way += 1.0;
        }
        let hue = (from[0] + way * share).rem_euclid(1.0);
        let [r, g, b] = color_of([hue, between(from[1], to[1]), between(from[2], to[2])]);
        Self::new(Kind::Color, &[r, g, b, between(alpha, other_alpha)])
    }
}

fn hue_of([r, g, b]: [f32; 3]) -> [f32; 3] {
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (sum, range) = (most + least, most - least);
    if range <= 0.0 {
        return [0.0, 0.0, sum / 2.0];
    }
    let saturation = range / if sum > 1.0 { 2.0 - sum } else { sum };
    let sector = if most == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if most == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    [sector / 6.0, saturation, sum / 2.0]
}

pub(crate) fn color_of([hue, saturation, lightness]: [f32; 3]) -> [f32; 3] {
    let strength = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|shift| {
        let place = (shift + hue * 12.0).rem_euclid(12.0);
        lightness - strength * (place - 3.0).min(9.0 - place).clamp(-1.0, 1.0)
    })
}

/// Which parts of a value are meant, in an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channels {
    count: u32,
    bits: u32,
    width: u32,
}

impl Channels {
    pub const LEN: usize = 12;

    /// Reads how `dcomp.dll` tells them; nothing for all of them.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        const IN_TWO_BITS: u32 = 1;
        let (words, _) = bytes.as_chunks();
        let word = |index: usize| words.get(index).map(|word| u32::from_le_bytes(*word));
        let width = if word(0)? == IN_TWO_BITS { 2 } else { 4 };
        Some(Self {
            count: word(1)? & 0xff,
            bits: word(2)?,
            width,
        })
    }

    fn indices(self) -> impl Iterator<Item = usize> {
        let mask = (1 << self.width) - 1;
        (0..self.count).rev().map(move |place| {
            let shifted = self.bits.checked_shr(place * self.width).unwrap_or(0);
            (shifted & mask) as usize
        })
    }

    /// The parts of a value that are meant.
    pub fn of(self, value: &Quantity) -> Quantity {
        let parts: Vec<f32> = self
            .indices()
            .map(|index| value.parts().get(index).copied().unwrap_or(0.0))
            .collect();
        Quantity::new(Kind::of_len(parts.len()), &parts)
    }

    /// Changes the parts that are meant.
    pub fn put(self, value: &Quantity, into: &mut [f32]) {
        for (index, part) in self.indices().zip(value.parts()) {
            if let Some(place) = into.get_mut(index) {
                *place = *part;
            }
        }
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.indices()
            .any(|index| other.indices().any(|other| index == other))
    }
}
