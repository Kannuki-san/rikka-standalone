use crate::Space;
use crate::quantity::{Kind, Quantity, color_of};

macro_rules! functions {
    ($($name:ident = $code:literal / $arity:expr,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Function {
            $($name,)*
        }

        impl Function {
            pub(crate) fn of(code: u32) -> Option<Self> {
                match code {
                    $($code => Some(Self::$name),)*
                    _ => None,
                }
            }

            pub(crate) fn arity(self) -> Option<usize> {
                match self {
                    $(Self::$name => $arity,)*
                }
            }
        }
    };
}

functions! {
    Absolute = 11 / Some(1),
    Negate = 12 / Some(1),
    Add = 13 / Some(2),
    Subtract = 14 / Some(2),
    Multiply = 15 / Some(2),
    Divide = 16 / Some(2),
    Remainder = 17 / Some(2),
    Least = 18 / Some(2),
    Most = 19 / Some(2),
    Clamp = 20 / Some(3),
    Scale = 21 / Some(2),
    Transform = 22 / Some(2),
    Inverse = 23 / Some(1),
    Mix = 24 / Some(3),
    MixColors = 25 / Some(3),
    MixColorsByHue = 26 / Some(3),
    Choose = 27 / Some(3),
    Length = 28 / Some(1),
    LengthSquared = 29 / Some(1),
    Distance = 30 / Some(2),
    DistanceSquared = 31 / Some(2),
    Normalize = 32 / Some(1),
    Slerp = 33 / Some(3),
    Concatenate = 34 / Some(2),
    Sine = 35 / Some(1),
    ArcSine = 36 / Some(1),
    Cosine = 37 / Some(1),
    ArcCosine = 38 / Some(1),
    Tangent = 39 / Some(1),
    ArcTangent = 40 / Some(1),
    Ceiling = 41 / Some(1),
    Floor = 42 / Some(1),
    Round = 43 / Some(1),
    SquareRoot = 44 / Some(1),
    Power = 45 / Some(2),
    Square = 46 / Some(1),
    DecimalLogarithm = 47 / Some(1),
    Logarithm = 48 / Some(1),
    ToDegrees = 49 / Some(1),
    ToRadians = 50 / Some(1),
    Equals = 53 / Some(2),
    Differs = 54 / Some(2),
    IsLess = 55 / Some(2),
    IsNotMore = 56 / Some(2),
    IsMore = 57 / Some(2),
    IsNotLess = 58 / Some(2),
    And = 59 / Some(2),
    Or = 60 / Some(2),
    Not = 61 / Some(1),
    Vector2 = 62 / Some(2),
    Vector3 = 63 / Some(3),
    Vector4 = 64 / Some(4),
    ColorOfHue = 65 / Some(3),
    Color = 66 / Some(4),
    Quaternion = 67 / Some(4),
    Matrix3x2 = 68 / Some(6),
    Matrix4x4 = 69 / Some(16),
    Rotation3x2 = 70 / None,
    Scale3x2 = 71 / None,
    Skew3x2 = 72 / None,
    Translation3x2 = 73 / None,
    Scale4x4 = 74 / None,
    Translation4x4 = 75 / None,
    AxisRotation4x4 = 76 / Some(2),
    RotationX4x4 = 77 / None,
    RotationY4x4 = 78 / None,
    RotationZ4x4 = 79 / None,
    MatrixOfQuaternion = 83 / Some(1),
    MatrixOfAngles = 84 / Some(3),
    QuaternionOfAxis = 85 / Some(2),
    MixQuaternions = 86 / Some(3),
    QuaternionOfMatrix = 87 / Some(1),
    QuaternionOfAngles = 88 / Some(3),
    FromMilliseconds = 89 / Some(1),
    FromSeconds = 90 / Some(1),
    FromMinutes = 91 / Some(1),
    DotProduct2 = 92 / Some(2),
    Transform2 = 93 / Some(2),
    TransformNormal2 = 94 / Some(2),
    CrossProduct = 95 / Some(2),
    DotProduct3 = 96 / Some(2),
    Transform3 = 97 / Some(2),
    TransformNormal3 = 98 / Some(2),
    DotProduct4 = 99 / Some(2),
    Transform4 = 100 / Some(2),
}

impl Function {
    pub(crate) fn has_count(self) -> bool {
        self.arity().is_none()
    }

    pub(crate) fn arity_on(self, stack: &[Quantity]) -> Option<usize> {
        let is_flat = |value: &Quantity| value.kind() == Kind::Matrix3x2;
        match self {
            Self::Matrix4x4 if stack.last().is_some_and(is_flat) => Some(1),
            _ => self.arity(),
        }
    }
}

pub(crate) fn apply(function: Function, values: &[Quantity]) -> Option<Quantity> {
    let first = values.first()?;
    let second = || values.get(1);
    let number = |index: usize| values.get(index).map(|value| value.first::<1>()[0]);
    let by_part = |change: fn(f32) -> f32| Some(first.map(change));
    let both = |join: fn(f32, f32) -> f32| Some(first.zip(second()?, join));
    let compared =
        |test: fn(f32, f32) -> bool| Some(Quantity::boolean(test(number(0)?, number(1)?)));
    let is_same = || Some(first.parts() == second()?.parts());
    let scalar = |value: f32| Some(Quantity::scalar(value));
    let product = || {
        Some(
            first
                .zip(second()?, |one, other| one * other)
                .parts()
                .iter()
                .sum(),
        )
    };
    let away = || Some(first.zip(second()?, |one, other| one - other).length());
    match function {
        Function::Absolute => by_part(f32::abs),
        Function::Negate => by_part(|part| -part),
        Function::Add => both(|one, other| one + other),
        Function::Subtract => both(|one, other| one - other),
        Function::Multiply => multiplied(first, second()?),
        Function::Divide => {
            let by = second()?;
            if by.kind() == Kind::Scalar {
                let by = by.first::<1>()[0];
                Some(first.map(|part| part / by))
            } else {
                both(|one, other| one / other)
            }
        }
        Function::Remainder => both(|one, other| one % other),
        Function::Least => both(f32::min),
        Function::Most => both(f32::max),
        Function::Clamp => Some(first.zip(second()?, f32::max).zip(values.get(2)?, f32::min)),
        Function::Scale => multiplied(first, second()?),
        Function::Transform
        | Function::Transform2
        | Function::Transform3
        | Function::Transform4 => transformed(first, second()?, true),
        Function::TransformNormal2 | Function::TransformNormal3 => {
            transformed(first, second()?, false)
        }
        Function::Inverse => inverted(first),
        Function::Mix | Function::Slerp | Function::MixColors | Function::MixQuaternions => {
            Some(first.mixed(second()?, number(2)?))
        }
        Function::MixColorsByHue => Some(first.mixed_by_hue(second()?, number(2)?)),
        Function::Choose => values.get(if first.is_true() { 1 } else { 2 }).copied(),
        Function::Length => scalar(first.length()),
        Function::LengthSquared => scalar(first.length().powi(2)),
        Function::Distance => scalar(away()?),
        Function::DistanceSquared => scalar(away()?.powi(2)),
        Function::Normalize => Some(first.normalized()),
        Function::Concatenate => {
            let turn = quaternion_product(second()?.first(), first.first());
            Some(Quantity::new(Kind::Quaternion, &turn))
        }
        Function::Sine => by_part(f32::sin),
        Function::ArcSine => by_part(|part| part.clamp(-1.0, 1.0).asin()),
        Function::Cosine => by_part(f32::cos),
        Function::ArcCosine => by_part(|part| part.clamp(-1.0, 1.0).acos()),
        Function::Tangent => by_part(f32::tan),
        Function::ArcTangent => by_part(f32::atan),
        Function::Ceiling => by_part(f32::ceil),
        Function::Floor => by_part(f32::floor),
        Function::Round => by_part(f32::round),
        Function::SquareRoot => by_part(|part| part.max(0.0).sqrt()),
        Function::Power => both(f32::powf),
        Function::Square => by_part(|part| part * part),
        Function::DecimalLogarithm => by_part(f32::log10),
        Function::Logarithm => by_part(f32::ln),
        Function::ToDegrees => by_part(f32::to_degrees),
        Function::ToRadians => by_part(f32::to_radians),
        Function::Equals => Some(Quantity::boolean(is_same()?)),
        Function::Differs => Some(Quantity::boolean(!is_same()?)),
        Function::IsLess => compared(|one, other| one < other),
        Function::IsNotMore => compared(|one, other| one <= other),
        Function::IsMore => compared(|one, other| one > other),
        Function::IsNotLess => compared(|one, other| one >= other),
        Function::And => Some(Quantity::boolean(first.is_true() && second()?.is_true())),
        Function::Or => Some(Quantity::boolean(first.is_true() || second()?.is_true())),
        Function::Not => Some(Quantity::boolean(!first.is_true())),
        Function::Vector2 => Some(joined(Kind::Vector2, values)),
        Function::Vector3 => Some(joined(Kind::Vector3, values)),
        Function::Vector4 => Some(joined(Kind::Vector4, values)),
        Function::Quaternion => Some(joined(Kind::Quaternion, values)),
        Function::Matrix3x2 => Some(joined(Kind::Matrix3x2, values)),
        Function::Matrix4x4 if first.kind() == Kind::Matrix3x2 => Some(matrix(&space_of(first)?)),
        Function::Matrix4x4 => Some(joined(Kind::Matrix4x4, values)),
        Function::ColorOfHue => {
            let [r, g, b] = color_of([number(0)? / 360.0, number(1)?, number(2)?]);
            Some(Quantity::new(Kind::Color, &[r, g, b, 1.0]))
        }
        Function::Color => {
            const MOST: f32 = 255.0;
            let [alpha, r, g, b] = [number(0)?, number(1)?, number(2)?, number(3)?];
            let parts = [r, g, b, alpha].map(|part| part / MOST);
            Some(Quantity::new(Kind::Color, &parts))
        }
        Function::Rotation3x2 => {
            let center = pair(&values[1..]);
            Some(flat(&Space::turned_flat(number(0)?.to_degrees(), center)))
        }
        Function::Scale3x2 => {
            let (factors, rest) = split_pair(values);
            Some(flat(&Space::scaled(
                [factors[0], factors[1], 1.0],
                with_depth(pair(rest)),
            )))
        }
        Function::Skew3x2 => {
            let (angles, rest) = split_pair(values);
            Some(flat(&Space::skewed(
                angles.map(f32::to_degrees),
                pair(rest),
            )))
        }
        Function::Translation3x2 => {
            let [x, y] = pair(values);
            Some(flat(&Space::offset([x, y, 0.0])))
        }
        Function::Scale4x4 => {
            let parts: Vec<f32> = values.iter().flat_map(Quantity::parts).copied().collect();
            let factors = match parts[..] {
                [all] => [all; 3],
                [x, y, z, ..] => [x, y, z],
                _ => return None,
            };
            let center = parts
                .get(3..6)
                .map_or([0.0; 3], |center| [center[0], center[1], center[2]]);
            Some(matrix(&Space::scaled(factors, center)))
        }
        Function::Translation4x4 => {
            let parts = joined(Kind::Vector3, values);
            Some(matrix(&Space::offset(parts.first())))
        }
        Function::AxisRotation4x4 => {
            let turn = Space::turned(number(1)?, first.first(), [0.0; 3]);
            Some(matrix(&turn))
        }
        Function::RotationX4x4 | Function::RotationY4x4 | Function::RotationZ4x4 => {
            let axis = match function {
                Function::RotationX4x4 => [1.0, 0.0, 0.0],
                Function::RotationY4x4 => [0.0, 1.0, 0.0],
                _ => [0.0, 0.0, 1.0],
            };
            let center = joined(Kind::Vector3, &values[1..]).first();
            Some(matrix(&Space::turned(number(0)?, axis, center)))
        }
        Function::MatrixOfQuaternion => Some(matrix(&Space::oriented(first.first()))),
        Function::MatrixOfAngles => {
            let turn = quaternion_of_angles(number(0)?, number(1)?, number(2)?);
            Some(matrix(&Space::oriented(turn)))
        }
        Function::QuaternionOfAxis => {
            let turn = quaternion_around(first.normalized().first(), number(1)?);
            Some(Quantity::new(Kind::Quaternion, &turn))
        }
        Function::QuaternionOfAngles => {
            let turn = quaternion_of_angles(number(0)?, number(1)?, number(2)?);
            Some(Quantity::new(Kind::Quaternion, &turn))
        }
        Function::QuaternionOfMatrix => {
            let turn = quaternion_of_matrix(&first.first());
            Some(Quantity::new(Kind::Quaternion, &turn))
        }
        Function::FromMilliseconds => Some(*first),
        Function::FromSeconds => by_part(|part| part * 1000.0),
        Function::FromMinutes => by_part(|part| part * 60_000.0),
        Function::DotProduct2 | Function::DotProduct3 | Function::DotProduct4 => scalar(product()?),
        Function::CrossProduct => {
            let ([x, y, z], [other_x, other_y, other_z]) =
                (first.first::<3>(), second()?.first::<3>());
            let parts = [
                y * other_z - z * other_y,
                z * other_x - x * other_z,
                x * other_y - y * other_x,
            ];
            Some(Quantity::new(Kind::Vector3, &parts))
        }
    }
}

fn joined(kind: Kind, values: &[Quantity]) -> Quantity {
    let parts: Vec<f32> = values.iter().flat_map(Quantity::parts).copied().collect();
    Quantity::new(kind, &parts)
}

fn pair(values: &[Quantity]) -> [f32; 2] {
    joined(Kind::Vector2, values).first()
}

fn with_depth([x, y]: [f32; 2]) -> [f32; 3] {
    [x, y, 0.0]
}

fn split_pair(values: &[Quantity]) -> ([f32; 2], &[Quantity]) {
    match values {
        [one, rest @ ..] if one.kind() == Kind::Vector2 => (one.first(), rest),
        [across, down, rest @ ..] => ([across.first::<1>()[0], down.first::<1>()[0]], rest),
        _ => ([0.0; 2], &[]),
    }
}

fn space_of(matrix: &Quantity) -> Option<Space> {
    match matrix.kind() {
        Kind::Matrix3x2 => Some(Space::flat(matrix.first())),
        Kind::Matrix4x4 => Some(Space(matrix.first())),
        Kind::Quaternion => Some(Space::oriented(matrix.first())),
        _ => None,
    }
}

fn flat(space: &Space) -> Quantity {
    Quantity::new(Kind::Matrix3x2, &space.flattened())
}

fn matrix(space: &Space) -> Quantity {
    Quantity::new(Kind::Matrix4x4, &space.0)
}

fn multiplied(one: &Quantity, other: &Quantity) -> Option<Quantity> {
    let is_matrix = |value: &Quantity| matches!(value.kind(), Kind::Matrix3x2 | Kind::Matrix4x4);
    Some(match (one.kind(), other.kind()) {
        (_, Kind::Scalar) => {
            let factor = other.first::<1>()[0];
            one.map(|part| part * factor)
        }
        (Kind::Scalar, _) => {
            let factor = one.first::<1>()[0];
            other.map(|part| part * factor)
        }
        (Kind::Quaternion, Kind::Quaternion) => {
            let turn = quaternion_product(one.first(), other.first());
            Quantity::new(Kind::Quaternion, &turn)
        }
        (Kind::Matrix3x2, Kind::Matrix3x2) => flat(&space_of(one)?.then(&space_of(other)?)),
        _ if is_matrix(one) && is_matrix(other) => matrix(&space_of(one)?.then(&space_of(other)?)),
        _ => one.zip(other, |one, other| one * other),
    })
}

fn transformed(point: &Quantity, by: &Quantity, is_place: bool) -> Option<Quantity> {
    let Space(m) = space_of(by)?;
    let [x, y, z, w] = match point.kind() {
        Kind::Vector2 | Kind::Vector3 => {
            let [x, y, z] = point.first();
            [x, y, z, f32::from(u8::from(is_place))]
        }
        _ => point.first(),
    };
    let parts: [f32; 4] = std::array::from_fn(|column| {
        x * m[column] + y * m[4 + column] + z * m[8 + column] + w * m[12 + column]
    });
    Some(Quantity::new(point.kind(), &parts))
}

fn inverted(value: &Quantity) -> Option<Quantity> {
    match value.kind() {
        Kind::Quaternion => {
            let [x, y, z, w] = value.first::<4>();
            let square = x * x + y * y + z * z + w * w;
            let parts = [-x, -y, -z, w].map(|part| part / square);
            Some(Quantity::new(Kind::Quaternion, &parts))
        }
        Kind::Matrix3x2 => Some(flat(&space_of(value)?.inverted()?)),
        _ => Some(matrix(&space_of(value)?.inverted()?)),
    }
}

fn quaternion_product([x, y, z, w]: [f32; 4], [ox, oy, oz, ow]: [f32; 4]) -> [f32; 4] {
    [
        x * ow + ox * w + (y * oz - z * oy),
        y * ow + oy * w + (z * ox - x * oz),
        z * ow + oz * w + (x * oy - y * ox),
        w * ow - (x * ox + y * oy + z * oz),
    ]
}

fn quaternion_around([x, y, z]: [f32; 3], angle: f32) -> [f32; 4] {
    let (sin, cos) = (angle / 2.0).sin_cos();
    [x * sin, y * sin, z * sin, cos]
}

fn quaternion_of_angles(yaw: f32, pitch: f32, roll: f32) -> [f32; 4] {
    let ([yaw_sin, yaw_cos], [pitch_sin, pitch_cos], [roll_sin, roll_cos]) =
        (halves(yaw), halves(pitch), halves(roll));
    [
        yaw_cos * pitch_sin * roll_cos + yaw_sin * pitch_cos * roll_sin,
        yaw_sin * pitch_cos * roll_cos - yaw_cos * pitch_sin * roll_sin,
        yaw_cos * pitch_cos * roll_sin - yaw_sin * pitch_sin * roll_cos,
        yaw_cos * pitch_cos * roll_cos + yaw_sin * pitch_sin * roll_sin,
    ]
}

fn halves(angle: f32) -> [f32; 2] {
    let (sin, cos) = (angle / 2.0).sin_cos();
    [sin, cos]
}

fn quaternion_of_matrix(m: &[f32; 16]) -> [f32; 4] {
    let at = |row: usize, column: usize| m[row * 4 + column];
    let trace = at(0, 0) + at(1, 1) + at(2, 2);
    if trace > 0.0 {
        let root = (trace + 1.0).sqrt();
        let half = 0.5 / root;
        return [
            (at(1, 2) - at(2, 1)) * half,
            (at(2, 0) - at(0, 2)) * half,
            (at(0, 1) - at(1, 0)) * half,
            root * 0.5,
        ];
    }
    let largest = (0..3)
        .max_by(|one, other| at(*one, *one).total_cmp(&at(*other, *other)))
        .unwrap_or(0);
    let (next, last) = ((largest + 1) % 3, (largest + 2) % 3);
    let root = (1.0 + at(largest, largest) - at(next, next) - at(last, last)).sqrt();
    let half = 0.5 / root;
    let mut turn = [0.0; 4];
    turn[largest] = 0.5 * root;
    turn[next] = (at(largest, next) + at(next, largest)) * half;
    turn[last] = (at(largest, last) + at(last, largest)) * half;
    turn[3] = (at(next, last) - at(last, next)) * half;
    turn
}
