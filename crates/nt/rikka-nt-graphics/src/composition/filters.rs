use std::sync::Arc;

use super::picture::{Contents, Picture};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Meeting {
    Blend(u32),
    Composite(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Curve {
    Linear([[f32; 2]; 4]),
    Gamma([[f32; 3]; 4]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Lamp {
    Distant([f32; 3]),
    Point([f32; 3]),
    Spot {
        at: [f32; 3],
        way: [f32; 3],
        focus: f32,
        cone: [f32; 2],
    },
}

fn unit(way: [f32; 3]) -> [f32; 3] {
    let len = way.iter().map(|part| part * part).sum::<f32>().sqrt();
    if len > 0.0 {
        way.map(|part| part / len)
    } else {
        way
    }
}

impl Lamp {
    pub(super) fn distant(turned: f32, raised: f32) -> Self {
        let (up, along) = raised.to_radians().sin_cos();
        let (down, across) = turned.to_radians().sin_cos();
        Self::Distant([across * along, down * along, up])
    }

    pub(super) fn spot(at: [f32; 3], target: [f32; 3], focus: f32, angle: f32) -> Self {
        const NARROW: f32 = 5.0;
        let angle = angle.abs();
        let end = if angle < NARROW {
            angle * 1.2
        } else {
            angle + 1.0
        };
        Self::Spot {
            at,
            way: unit(std::array::from_fn(|axis| target[axis] - at[axis])),
            focus,
            cone: [angle, end].map(|angle| angle.to_radians().cos()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Filter {
    Resize,
    Blur {
        deviation: f32,
        is_down: bool,
        bounds: [f32; 4],
    },
    Matrix {
        rows: [f32; 20],
        is_multiplied: bool,
        is_clamped: bool,
    },
    Meet(Meeting),
    Arithmetic {
        factors: [f32; 4],
        is_clamped: bool,
    },
    CrossFade(f32),
    Mask,
    Curves {
        curve: Curve,
        is_off: [bool; 4],
        is_clamped: bool,
    },
    Contrast {
        amount: f32,
        is_clamped: bool,
    },
    Border {
        modes: [u32; 2],
        bounds: [f32; 4],
    },
    Move {
        back: [f32; 6],
        is_nearest: bool,
    },
    Noise {
        frequency: [f32; 2],
        offset: [f32; 2],
    },
    Light {
        lamp: Lamp,
        amount: f32,
        color: [f32; 3],
        shine: Option<f32>,
        size: [f32; 2],
        corner: [f32; 2],
    },
}

fn colors(rows: [[f32; 3]; 3]) -> Filter {
    let mut matrix = [0.0; 20];
    for (from, row) in rows.iter().enumerate() {
        matrix[from * 4..from * 4 + 3].copy_from_slice(row);
    }
    matrix[15] = 1.0;
    Filter::Matrix {
        rows: matrix,
        is_multiplied: true,
        is_clamped: false,
    }
}

impl Filter {
    const BRIGHTNESS: [f32; 3] = [0.2126, 0.7152, 0.0722];

    pub(super) fn saturation(amount: f32) -> Self {
        colors(std::array::from_fn(|from| {
            std::array::from_fn(|to| {
                let own = if from == to { amount } else { 0.0 };
                Self::BRIGHTNESS[from] * (1.0 - amount) + own
            })
        }))
    }

    pub(super) fn hue(angle: f32) -> Self {
        const STILL: [[f32; 3]; 3] = [[0.213; 3], [0.715; 3], [0.072; 3]];
        const BY_COS: [[f32; 3]; 3] = [
            [0.787, -0.213, -0.213],
            [-0.715, 0.285, -0.715],
            [-0.072, -0.072, 0.928],
        ];
        const BY_SIN: [[f32; 3]; 3] = [
            [-0.213, 0.143, -0.787],
            [-0.715, 0.140, 0.715],
            [0.928, -0.283, 0.072],
        ];
        let (sin, cos) = angle.sin_cos();
        colors(std::array::from_fn(|from| {
            std::array::from_fn(|to| {
                STILL[from][to] + cos * BY_COS[from][to] + sin * BY_SIN[from][to]
            })
        }))
    }

    pub(super) fn grayscale() -> Self {
        colors(Self::BRIGHTNESS.map(|weight| [weight; 3]))
    }

    pub(super) fn sepia(amount: f32) -> Self {
        const FULL: [[f32; 3]; 3] = [
            [0.393, 0.349, 0.272],
            [0.769, 0.686, 0.534],
            [0.189, 0.168, 0.131],
        ];
        colors(std::array::from_fn(|from| {
            std::array::from_fn(|to| {
                let own = f32::from(u8::from(from == to));
                own + (FULL[from][to] - own) * amount
            })
        }))
    }

    pub(super) fn times(factors: [f32; 4], is_clamped: bool) -> Self {
        let mut rows = [0.0; 20];
        for (index, factor) in factors.into_iter().enumerate() {
            rows[index * 5] = factor;
        }
        Self::Matrix {
            rows,
            is_multiplied: true,
            is_clamped,
        }
    }

    pub(super) fn opacity(amount: f32) -> Self {
        Self::times([amount; 4], false)
    }

    pub(super) fn exposure(stops: f32) -> Self {
        let factor = stops.exp2();
        Self::times([factor, factor, factor, 1.0], false)
    }

    pub(super) fn invert() -> Self {
        let mut rows = [0.0; 20];
        for channel in 0..3 {
            rows[channel * 5] = -1.0;
            rows[12 + channel] = 1.0;
        }
        rows[15] = 1.0;
        Self::Matrix {
            rows,
            is_multiplied: true,
            is_clamped: false,
        }
    }

    pub(super) fn luminance_to_alpha() -> Self {
        let mut rows = [0.0; 20];
        for (channel, weight) in Self::BRIGHTNESS.into_iter().enumerate() {
            rows[channel * 4 + 3] = weight;
        }
        Self::Matrix {
            rows,
            is_multiplied: true,
            is_clamped: false,
        }
    }

    pub(super) fn temperature(warmth: f32, tint: f32) -> Self {
        const STRENGTH: f32 = 0.25;
        let (warmth, tint) = (warmth * STRENGTH, tint * STRENGTH);
        let factors = [
            1.0 + warmth + tint / 2.0,
            1.0 - tint,
            1.0 - warmth + tint / 2.0,
            1.0,
        ];
        Self::times(factors, true)
    }

    pub(super) fn of(self, inputs: Vec<Arc<Picture>>) -> Arc<Picture> {
        let extent = inputs.iter().fold([1; 2], |extent: [u32; 2], input| {
            [0, 1].map(|axis| extent[axis].max(input.extent[axis]))
        });
        Picture::new(extent, Contents::Filter(self, inputs))
    }
}

pub(super) fn blurred(picture: Arc<Picture>, deviation: f32, bounds: [f32; 4]) -> Arc<Picture> {
    const LEAST: f32 = 0.05;
    const MOST: f32 = 5.0;
    if deviation < LEAST {
        return picture;
    }
    let mut picture = picture;
    let mut deviations = [deviation; 2];
    while deviations.iter().any(|deviation| *deviation > MOST) {
        let extent = picture.extent;
        let smaller = [0, 1].map(|axis| {
            if deviations[axis] > MOST {
                extent[axis].div_ceil(2)
            } else {
                extent[axis]
            }
        });
        if smaller == extent {
            break;
        }
        for axis in 0..2 {
            deviations[axis] *= smaller[axis] as f32 / extent[axis] as f32;
        }
        picture = Picture::new(smaller, Contents::Filter(Filter::Resize, vec![picture]));
    }
    for (is_down, deviation) in [false, true].into_iter().zip(deviations) {
        let blur = Filter::Blur {
            deviation,
            is_down,
            bounds,
        };
        picture = blur.of(vec![picture]);
    }
    picture
}
