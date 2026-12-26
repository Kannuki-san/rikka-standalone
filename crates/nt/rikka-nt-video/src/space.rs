/// How numbers stand for colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Signal {
    Rgb,
    /// Brightness, and how much bluer and redder than that.
    Yuv(Matrix),
}

/// How brightness is made up of red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Range {
    Full,
    /// From 16 to 235, or 240 for colours, of 255.
    Studio,
}

/// How numbers grow with light, by the numbers the shader knows them by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Transfer {
    Linear = 0,
    Gamma22 = 1,
    Gamma24 = 2,
    Pq = 3,
    Hlg = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Primaries {
    Bt709,
    Bt2020,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Space {
    pub signal: Signal,
    pub range: Range,
    pub transfer: Transfer,
    pub primaries: Primaries,
    /// Whether chroma lies as high as the first row rather than between two.
    pub is_top_left: bool,
}

impl Default for Space {
    fn default() -> Self {
        Self::RGB
    }
}

/// How numbers of a format lie between nothing and one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Depth {
    Eight,
    /// Ten bits by themselves.
    Ten,
    /// Ten bits or more at the upper end of sixteen.
    Sixteen,
    /// Real numbers.
    Real,
}

impl Depth {
    fn steps(self) -> (f32, f32) {
        match self {
            Self::Eight | Self::Real => (255.0, 255.0),
            Self::Ten => (1023.0 / 4.0, 1023.0 / 4.0),
            Self::Sixteen => (65535.0 / 256.0, 65472.0 / 256.0),
        }
    }
}

/// Changes to a picture a program asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Added to brightness, of which the brightest has one.
    pub brightness: f32,
    pub contrast: f32,
    /// In degrees.
    pub hue: f32,
    pub saturation: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            hue: 0.0,
            saturation: 1.0,
        }
    }
}

/// How bright things are, in nits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// The brightest a picture for bright screens gets.
    pub peak: f32,
    /// White of usual pictures among bright ones.
    pub white: f32,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            peak: 1000.0,
            white: 203.0,
        }
    }
}

pub(crate) type Affine = [[f32; 4]; 3];
type Linear = [[f32; 3]; 3];

/// Everything it takes to get from the numbers of one picture to those of
/// another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conversion {
    /// From numbers to red, green and blue as they are coded.
    pub decode: Affine,
    /// The other way round, for what comes out.
    pub encode: Affine,
    /// From light to light, between the curves.
    pub light: Linear,
    pub from: Transfer,
    pub to: Transfer,
    /// Whether light is gone through at all.
    pub changes_light: bool,
    /// How many times as bright as the target's white the source gets, or
    /// nothing where everything has room.
    pub peak: Option<f32>,
}

const IDENTITY: Affine = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

fn joined(second: &Affine, first: &Affine) -> Affine {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            let sum: f32 = (0..3)
                .map(|inner| second[row][inner] * first[inner][column])
                .sum();
            sum + if column == 3 { second[row][3] } else { 0.0 }
        })
    })
}

fn multiplied(second: &Linear, first: &Linear) -> Linear {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            (0..3)
                .map(|inner| second[row][inner] * first[inner][column])
                .sum()
        })
    })
}

impl Matrix {
    fn weights(self) -> (f32, f32) {
        match self {
            Self::Bt601 => (0.299, 0.114),
            Self::Bt709 => (0.2126, 0.0722),
            Self::Bt2020 => (0.2627, 0.0593),
        }
    }

    fn to_rgb(self) -> Affine {
        let (red, blue) = self.weights();
        let green = 1.0 - red - blue;
        let (from_red, from_blue) = (2.0 * (1.0 - red), 2.0 * (1.0 - blue));
        [
            [1.0, 0.0, from_red, 0.0],
            [1.0, -from_blue * blue / green, -from_red * red / green, 0.0],
            [1.0, from_blue, 0.0, 0.0],
        ]
    }

    fn of_rgb(self) -> Affine {
        let (red, blue) = self.weights();
        let green = 1.0 - red - blue;
        let (to_red, to_blue) = (0.5 / (1.0 - red), 0.5 / (1.0 - blue));
        [
            [red, green, blue, 0.0],
            [-red * to_blue, -green * to_blue, 0.5, 0.0],
            [0.5, -green * to_red, -blue * to_red, 0.0],
        ]
    }
}

impl Primaries {
    const TO_BT2020: Linear = [
        [0.627_403_9, 0.329_283_03, 0.043_313_066],
        [0.069_097_29, 0.919_540_4, 0.011_362_316],
        [0.016_391_44, 0.088_013_31, 0.895_595_25],
    ];
    const TO_BT709: Linear = [
        [1.660_491, -0.587_641_1, -0.072_849_86],
        [-0.124_550_47, 1.132_899_9, -0.008_349_42],
        [-0.018_150_763, -0.100_578_9, 1.118_729_7],
    ];
    const SAME: Linear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn to(self, other: Self) -> Linear {
        match (self, other) {
            (Self::Bt709, Self::Bt2020) => Self::TO_BT2020,
            (Self::Bt2020, Self::Bt709) => Self::TO_BT709,
            _ => Self::SAME,
        }
    }
}

impl Transfer {
    fn is_for_bright_screens(self) -> bool {
        matches!(self, Self::Pq | Self::Hlg)
    }

    fn unit(self, white: f32) -> f32 {
        const LINEAR_UNIT: f32 = 80.0;
        const PQ_UNIT: f32 = 10_000.0;
        const HLG_UNIT: f32 = 1000.0;
        match self {
            Self::Linear => LINEAR_UNIT,
            Self::Gamma22 | Self::Gamma24 => white,
            Self::Pq => PQ_UNIT,
            Self::Hlg => HLG_UNIT,
        }
    }
}

impl Space {
    pub const RGB: Self = Self {
        signal: Signal::Rgb,
        range: Range::Full,
        transfer: Transfer::Gamma22,
        primaries: Primaries::Bt709,
        is_top_left: false,
    };

    const fn yuv(matrix: Matrix) -> Self {
        Self {
            signal: Signal::Yuv(matrix),
            range: Range::Studio,
            transfer: Transfer::Gamma22,
            primaries: match matrix {
                Matrix::Bt2020 => Primaries::Bt2020,
                Matrix::Bt601 | Matrix::Bt709 => Primaries::Bt709,
            },
            is_top_left: false,
        }
    }

    const fn full(self) -> Self {
        Self {
            range: Range::Full,
            ..self
        }
    }

    const fn studio(self) -> Self {
        Self {
            range: Range::Studio,
            ..self
        }
    }

    const fn curved(self, transfer: Transfer) -> Self {
        Self { transfer, ..self }
    }

    const fn wide(self) -> Self {
        Self {
            primaries: Primaries::Bt2020,
            ..self
        }
    }

    const fn top_left(self) -> Self {
        Self {
            is_top_left: true,
            ..self
        }
    }

    /// The space `DXGI_COLOR_SPACE_TYPE` numbers so.
    #[must_use]
    pub const fn from_number(number: u32) -> Option<Self> {
        use Matrix::{Bt601, Bt709, Bt2020};
        use Transfer::{Gamma24, Hlg, Linear, Pq};
        Some(match number {
            0 => Self::RGB,
            1 => Self::RGB.curved(Linear),
            2 => Self::RGB.studio(),
            3 => Self::RGB.studio().wide(),
            5 | 7 => Self::yuv(Bt601).full(),
            6 => Self::yuv(Bt601),
            8 => Self::yuv(Bt709),
            9 => Self::yuv(Bt709).full(),
            10 => Self::yuv(Bt2020),
            11 => Self::yuv(Bt2020).full(),
            12 => Self::RGB.wide().curved(Pq),
            13 => Self::yuv(Bt2020).curved(Pq),
            14 => Self::RGB.studio().wide().curved(Pq),
            15 => Self::yuv(Bt2020).top_left(),
            16 => Self::yuv(Bt2020).curved(Pq).top_left(),
            17 => Self::RGB.wide(),
            18 => Self::yuv(Bt2020).curved(Hlg).top_left(),
            19 => Self::yuv(Bt2020).full().curved(Hlg).top_left(),
            20 => Self::RGB.studio().curved(Gamma24),
            21 => Self::RGB.studio().wide().curved(Gamma24),
            22 => Self::yuv(Bt709).curved(Gamma24),
            23 => Self::yuv(Bt2020).curved(Gamma24),
            24 => Self::yuv(Bt2020).curved(Gamma24).top_left(),
            _ => return None,
        })
    }

    /// The space the bits of `D3D11_VIDEO_PROCESSOR_COLOR_SPACE` mean for a
    /// format that is YUV or not.
    #[must_use]
    pub const fn from_flags(flags: u32, is_yuv: bool) -> Self {
        const LIMITS_RGB: u32 = 1 << 1;
        const IS_BT709: u32 = 1 << 2;
        const FULL_YUV: u32 = 2;
        if is_yuv {
            let matrix = if flags & IS_BT709 == 0 {
                Matrix::Bt601
            } else {
                Matrix::Bt709
            };
            let space = Self::yuv(matrix);
            if flags >> 4 & 3 == FULL_YUV {
                space.full()
            } else {
                space
            }
        } else if flags & LIMITS_RGB == 0 {
            Self::RGB
        } else {
            Self::RGB.studio()
        }
    }

    /// The same space for a format of the other kind, where a program gave one
    /// that cannot be.
    #[must_use]
    pub const fn fitting(self, is_yuv: bool) -> Self {
        match (self.signal, is_yuv) {
            (Signal::Rgb, true) => {
                let matrix = match self.primaries {
                    Primaries::Bt709 => Matrix::Bt709,
                    Primaries::Bt2020 => Matrix::Bt2020,
                };
                Self {
                    transfer: self.transfer,
                    ..Self::yuv(matrix)
                }
            }
            (Signal::Yuv(_), false) => Self {
                signal: Signal::Rgb,
                range: Range::Full,
                ..self
            },
            _ => self,
        }
    }

    fn expand(self, depth: Depth) -> Affine {
        const DARKEST: f32 = 16.0;
        const BRIGHTEST: f32 = 219.0;
        const MOST_COLORED: f32 = 224.0;
        const UNCOLORED: f32 = 128.0;
        if depth == Depth::Real {
            return IDENTITY;
        }
        let (step, full) = depth.steps();
        let plain = |scale: f32, zero: f32| (step / scale, -zero / scale);
        let (luma, chroma) = match (self.signal, self.range) {
            (Signal::Rgb, Range::Full) => (plain(full, 0.0), plain(full, 0.0)),
            (Signal::Rgb, Range::Studio) => (plain(BRIGHTEST, DARKEST), plain(BRIGHTEST, DARKEST)),
            (Signal::Yuv(_), Range::Full) => (plain(full, 0.0), plain(full, UNCOLORED)),
            (Signal::Yuv(_), Range::Studio) => {
                (plain(BRIGHTEST, DARKEST), plain(MOST_COLORED, UNCOLORED))
            }
        };
        [
            [luma.0, 0.0, 0.0, luma.1],
            [0.0, chroma.0, 0.0, chroma.1],
            [0.0, 0.0, chroma.0, chroma.1],
        ]
    }

    fn compress(self, depth: Depth) -> Affine {
        let mut back = IDENTITY;
        for (index, row) in self.expand(depth).iter().enumerate() {
            back[index][index] = 1.0 / row[index];
            back[index][3] = -row[3] / row[index];
        }
        back
    }

    fn decode(self, depth: Depth, tuning: &Tuning) -> Affine {
        let expanded = self.expand(depth);
        let is_tuned = *tuning != Tuning::default();
        let (matrix, to_yuv) = match self.signal {
            Signal::Yuv(matrix) => (matrix, IDENTITY),
            Signal::Rgb if is_tuned => (Matrix::Bt709, Matrix::Bt709.of_rgb()),
            Signal::Rgb => return expanded,
        };
        let yuv = joined(&to_yuv, &expanded);
        joined(&matrix.to_rgb(), &joined(&tuning.matrix(), &yuv))
    }

    fn encode(self, depth: Depth) -> Affine {
        let compressed = self.compress(depth);
        match self.signal {
            Signal::Rgb => compressed,
            Signal::Yuv(matrix) => joined(&compressed, &matrix.of_rgb()),
        }
    }
}

impl Tuning {
    fn matrix(&self) -> Affine {
        let (sine, cosine) = self.hue.to_radians().sin_cos();
        let strength = self.contrast * self.saturation;
        [
            [self.contrast, 0.0, 0.0, self.brightness],
            [0.0, cosine * strength, sine * strength, 0.0],
            [0.0, -sine * strength, cosine * strength, 0.0],
        ]
    }
}

impl Conversion {
    #[must_use]
    pub fn new(
        (from, from_depth): (Space, Depth),
        (to, to_depth): (Space, Depth),
        tuning: &Tuning,
        light: Light,
    ) -> Self {
        const USUAL_WHITE: f32 = 80.0;
        let is_bright = |space: Space| space.transfer.is_for_bright_screens();
        let white = if is_bright(from) || is_bright(to) {
            light.white
        } else {
            USUAL_WHITE
        };
        let ratio = from.transfer.unit(white) / to.transfer.unit(white);
        let gamut = from.primaries.to(to.primaries);
        let scale: Linear = Primaries::SAME.map(|row| row.map(|value| value * ratio));
        let has_little_room = matches!(to.transfer, Transfer::Gamma22 | Transfer::Gamma24);
        let peak = light.peak / to.transfer.unit(white);
        Self {
            decode: from.decode(from_depth, tuning),
            encode: to.encode(to_depth),
            light: multiplied(&scale, &gamut),
            from: from.transfer,
            to: to.transfer,
            changes_light: from.transfer != to.transfer || from.primaries != to.primaries,
            peak: (is_bright(from) && has_little_room && peak > 1.0).then_some(peak),
        }
    }

    /// What a colour of the target's kind turns into, without its curve.
    #[must_use]
    pub fn encoded(&self, color: [f32; 3]) -> [f32; 3] {
        applied(&self.encode, color)
    }
}

pub(crate) fn applied(matrix: &Affine, [a, b, c]: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * a + row[1] * b + row[2] * c + row[3])
}

impl Conversion {
    /// Numbers of one picture in those of the other, where both have the same
    /// curve and primaries.
    #[must_use]
    pub fn apply(&self, color: [f32; 3]) -> [f32; 3] {
        applied(&self.encode, applied(&self.decode, color))
    }
}
