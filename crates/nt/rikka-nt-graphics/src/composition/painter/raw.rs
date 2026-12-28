use super::super::filters::{Curve, Filter, Lamp, Meeting};
use super::super::picture::{Clip, Course, Gradient, Spread};
use rikka_nt_motion::Way;

pub(super) const NO_IMAGE: u32 = u32::MAX;
pub(super) const GRADIENT: u32 = u32::MAX - 1;

pub(super) mod flag {
    pub(in crate::composition::painter) const IS_OPAQUE: u32 = 1 << 4;
    pub(in crate::composition::painter) const IS_LINEAR: u32 = 1 << 5;
    pub(in crate::composition::painter) const IS_NEAREST: u32 = 1 << 6;
    pub(in crate::composition::painter) const PAINT_IS_ALONE: u32 = 1 << 7;
    pub(in crate::composition::painter) const MASK_IS_ALONE: u32 = 1 << 8;
    pub(in crate::composition::painter) const IS_LEAST: u32 = 1 << 9;
    pub(in crate::composition::painter) const IS_HDR10: u32 = 1 << 10;
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Quad {
    pub(super) area: [f32; 4],
    pub(super) way: [[f32; 4]; 3],
    pub(super) color: [f32; 4],
    pub(super) paint_way: [f32; 4],
    pub(super) paint_bounds: [f32; 4],
    pub(super) mask_way: [f32; 4],
    pub(super) mask_bounds: [f32; 4],
    pub(super) shifts: [f32; 4],
    pub(super) clip: [f32; 4],
    pub(super) course: [f32; 4],
    pub(super) origin: [f32; 4],
    pub(super) what: [u32; 4],
    pub(super) gradient: [u32; 4],
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct RawClip {
    way: [[f32; 4]; 3],
    area: [f32; 4],
    radii_x: [f32; 4],
    radii_y: [f32; 4],
}

impl RawClip {
    pub(super) fn new(clip: &Clip, [x, y]: [f32; 2]) -> Self {
        Self {
            way: rows(Way::offset(x, y).then(clip.way)),
            area: clip.area,
            radii_x: clip.radii.map(|[across, _]| across),
            radii_y: clip.radii.map(|[_, down]| down),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct RawStop {
    pub(super) color: [f32; 4],
    pub(super) place: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Push {
    pub(super) quads: u64,
    pub(super) clips: u64,
    pub(super) stops: u64,
    pub(super) filters: u64,
    pub(super) extent: [f32; 2],
}

pub(super) fn rows(way: Way) -> [[f32; 4]; 3] {
    let [a, b, p, c, d, q, x, y, r] = way.0;
    [[a, b, p, 0.0], [c, d, q, 0.0], [x, y, r, 0.0]]
}

pub(super) fn course_of(gradient: &Gradient) -> ([f32; 4], [f32; 4], u32) {
    const AROUND: u32 = 1 << 0;
    const REPEATS: u32 = 1 << 1;
    const MIRRORS: u32 = 1 << 2;
    let spread = match gradient.spread {
        Spread::Clamp => 0,
        Spread::Repeat => REPEATS,
        Spread::Mirror => MIRRORS,
    };
    match gradient.course {
        Course::Along([x, y], [to_x, to_y]) => ([x, y, to_x, to_y], [0.0; 4], spread),
        Course::Around {
            center: [x, y],
            radius: [across, down],
            origin: [origin_x, origin_y],
        } => (
            [x, y, across, down],
            [origin_x, origin_y, 0.0, 0.0],
            spread | AROUND,
        ),
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(super) struct RawFilter {
    pub(super) what: [u32; 4],
    pub(super) images: [u32; 4],
    pub(super) shares: [f32; 4],
    pub(super) texels: [f32; 4],
    bounds: [f32; 4],
    numbers: [[f32; 4]; 5],
}

impl RawFilter {
    pub(super) fn new(filter: &Filter) -> Self {
        const IS_MULTIPLIED: u32 = 1 << 0;
        const IS_CLAMPED: u32 = 1 << 1;
        const IS_NEAREST: u32 = 1 << 2;
        const IS_DOWN: u32 = 1 << 3;
        const FIRST_IS_OFF: u32 = 1 << 4;
        const IS_SHINE: u32 = 1 << 8;
        let on = |is_on: bool, flag: u32| if is_on { flag } else { 0 };
        let mut raw = Self {
            bounds: [0.0, 0.0, 1.0, 1.0],
            ..Self::default()
        };
        let mut numbers = [[0.0; 4]; 5];
        let (kind, mode, flags) = match filter {
            Filter::Resize => (0, 0, 0),
            Filter::Blur {
                deviation,
                is_down,
                bounds,
            } => {
                raw.bounds = *bounds;
                numbers[0][0] = *deviation;
                (1, 0, on(*is_down, IS_DOWN))
            }
            Filter::Matrix {
                rows,
                is_multiplied,
                is_clamped,
            } => {
                let (all, _) = rows.as_chunks();
                numbers.copy_from_slice(all);
                let flags = on(*is_multiplied, IS_MULTIPLIED) | on(*is_clamped, IS_CLAMPED);
                (2, 0, flags)
            }
            Filter::Meet(Meeting::Blend(mode)) => (3, *mode, 0),
            Filter::Meet(Meeting::Composite(mode)) => (4, *mode, 0),
            Filter::Arithmetic {
                factors,
                is_clamped,
            } => {
                numbers[0] = *factors;
                (5, 0, on(*is_clamped, IS_CLAMPED))
            }
            Filter::CrossFade(share) => {
                numbers[0][0] = *share;
                (6, 0, 0)
            }
            Filter::Mask => (7, 0, 0),
            Filter::Curves {
                curve,
                is_off,
                is_clamped,
            } => {
                let kind = match curve {
                    Curve::Linear(channels) => {
                        for (own, [offset, slope]) in numbers.iter_mut().zip(channels) {
                            *own = [*offset, *slope, 0.0, 0.0];
                        }
                        8
                    }
                    Curve::Gamma(channels) => {
                        for (own, [amplitude, exponent, offset]) in numbers.iter_mut().zip(channels)
                        {
                            *own = [*amplitude, *exponent, *offset, 0.0];
                        }
                        9
                    }
                };
                let mut flags = on(*is_clamped, IS_CLAMPED);
                for (channel, is_off) in is_off.iter().enumerate() {
                    flags |= on(*is_off, FIRST_IS_OFF << channel);
                }
                (kind, 0, flags)
            }
            Filter::Contrast { amount, is_clamped } => {
                numbers[0][0] = *amount;
                (10, 0, on(*is_clamped, IS_CLAMPED))
            }
            Filter::Border {
                modes: [across, down],
                bounds,
            } => {
                raw.bounds = *bounds;
                (11, across | down << 4, 0)
            }
            Filter::Move {
                back: [a, b, c, d, x, y],
                is_nearest,
            } => {
                numbers[0] = [*a, *b, *c, *d];
                numbers[1] = [*x, *y, 0.0, 0.0];
                (12, 0, on(*is_nearest, IS_NEAREST))
            }
            Filter::Noise { frequency, offset } => {
                numbers[0] = [frequency[0], frequency[1], offset[0], offset[1]];
                (13, 0, 0)
            }
            Filter::Light {
                lamp,
                amount,
                color: [r, g, b],
                shine,
                size,
                corner,
            } => {
                let (mode, [x, y, z]) = match lamp {
                    Lamp::Distant(way) => (0, *way),
                    Lamp::Point(at) => (1, *at),
                    Lamp::Spot {
                        at,
                        way: [x, y, z],
                        focus,
                        cone: [start, end],
                    } => {
                        numbers[1] = [*x, *y, *z, *focus];
                        numbers[2] = [*start, *end, 0.0, 0.0];
                        (2, *at)
                    }
                };
                numbers[0] = [x, y, z, *amount];
                numbers[2][2] = shine.unwrap_or_default();
                numbers[3] = [*r, *g, *b, 0.0];
                numbers[4] = [size[0], size[1], corner[0], corner[1]];
                (14, mode, on(shine.is_some(), IS_SHINE))
            }
        };
        raw.what = [kind, mode, flags, 0];
        raw.numbers = numbers;
        raw
    }
}
