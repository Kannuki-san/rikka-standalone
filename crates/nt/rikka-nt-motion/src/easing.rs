#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    In,
    Out,
    Both,
}

impl Side {
    fn of(number: f32) -> Self {
        match number as i32 {
            0 => Self::In,
            1 => Self::Out,
            _ => Self::Both,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Curve {
    Back { amplitude: f64 },
    Bounce { count: f64, bounciness: f64 },
    Circle,
    Elastic { count: f64, springiness: f64 },
    Exponential { exponent: f64 },
    Power { power: f64 },
    Sine,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Steps {
    count: f32,
    first: f32,
    last: f32,
    has_start: bool,
    has_end: bool,
}

impl Steps {
    fn new([count, first, last, flags]: [f32; 4]) -> Self {
        let count = count.max(1.0);
        let (first, last) = (first.clamp(0.0, count), last.clamp(0.0, count));
        let flags = flags as u32;
        let has_start = flags & 1 != 0 && last > first;
        let has_end = flags & 2 != 0 && last - first > f32::from(u8::from(has_start));
        Self {
            count,
            first: first + f32::from(u8::from(has_start)),
            last: last - f32::from(u8::from(has_end)),
            has_start,
            has_end,
        }
    }

    fn at(self, time: f32) -> f32 {
        let climbed = self.last - self.first + 1.0;
        let step = if time <= 0.0 && self.has_start {
            self.first - 1.0
        } else if time >= 1.0 {
            self.last + f32::from(u8::from(self.has_end))
        } else {
            self.first + (time * climbed).floor()
        };
        step / self.count
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Easing {
    Linear,
    Bezier([f32; 4]),
    Steps(Steps),
    Curved(Side, Curve),
}

impl Easing {
    pub(crate) fn read(kind: u32, parameters: [f32; 4]) -> Self {
        let [first, second, third, _] = parameters;
        let (second_wide, third_wide) = (f64::from(second), f64::from(third));
        let curve = match kind {
            1 => return Self::Bezier(parameters),
            2 => return Self::Steps(Steps::new(parameters)),
            0x1_0001 => Curve::Back {
                amplitude: second_wide,
            },
            0x1_0002 => Curve::Bounce {
                count: second_wide,
                bounciness: third_wide,
            },
            0x1_0003 => Curve::Circle,
            0x1_0004 => Curve::Elastic {
                count: second_wide,
                springiness: third_wide,
            },
            0x1_0005 => Curve::Exponential {
                exponent: second_wide,
            },
            0x1_0006 => Curve::Power { power: second_wide },
            0x1_0007 => Curve::Sine,
            _ => return Self::Linear,
        };
        Self::Curved(Side::of(first), curve)
    }

    pub(crate) fn at(self, time: f32) -> f32 {
        match self {
            Self::Linear => time,
            Self::Bezier(points) => bezier(points, time),
            Self::Steps(steps) => steps.at(time),
            Self::Curved(side, curve) => {
                let time = f64::from(time);
                let value = match side {
                    Side::In => curve.at(time),
                    Side::Out => 1.0 - curve.at(1.0 - time),
                    Side::Both if time <= 0.5 => curve.at(time * 2.0) / 2.0,
                    Side::Both => 1.0 - curve.at(2.0 - time * 2.0) / 2.0,
                };
                value as f32
            }
        }
    }
}

impl Curve {
    fn at(self, time: f64) -> f64 {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        match self {
            Self::Back { amplitude } => time.powi(3) - time * amplitude * (PI * time).sin(),
            Self::Bounce { count, bounciness } => bounce(time, count.max(0.0), bounciness),
            Self::Circle => 1.0 - (1.0 - time * time).max(0.0).sqrt(),
            Self::Elastic { count, springiness } => {
                let stretch = if springiness.abs() < 1e-9 {
                    time
                } else {
                    (springiness * time).exp_m1() / springiness.exp_m1()
                };
                stretch * ((TAU * count.max(0.0) + FRAC_PI_2) * time).sin()
            }
            Self::Exponential { exponent } => {
                if exponent.abs() < 1e-9 {
                    time
                } else {
                    (exponent * time).exp_m1() / exponent.exp_m1()
                }
            }
            Self::Power { power } => time.powf(power.max(0.0)),
            Self::Sine => 1.0 - (FRAC_PI_2 * (1.0 - time)).sin(),
        }
    }
}

fn bounce(time: f64, count: f64, bounciness: f64) -> f64 {
    const LEAST: f64 = 1.001;
    let factor = bounciness.max(LEAST);
    let grown = factor.powf(count);
    let len = (1.0 - grown) / (1.0 - factor) + grown * 0.5;
    let place = time * len;
    let index = (-place * (1.0 - factor) + 1.0).ln() / factor.ln();
    let index = index.floor();
    let edge = |index: f64| (1.0 - factor.powf(index)) / (1.0 - factor) / len;
    let (start, end) = (edge(index), edge(index + 1.0));
    let middle = (start + end) / 2.0;
    let (away, half) = (time - middle, middle - start);
    let height = factor.recip().powf(count - index);
    -height / (half * half) * (away - half) * (away + half)
}

fn bezier([x1, y1, x2, y2]: [f32; 4], time: f32) -> f32 {
    const STEPS: u32 = 24;
    if time <= 0.0 || time >= 1.0 {
        return time.clamp(0.0, 1.0);
    }
    let along = |first: f32, second: f32, place: f32| {
        let rest = 1.0 - place;
        3.0 * rest * rest * place * first
            + 3.0 * rest * place * place * second
            + place * place * place
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..STEPS {
        let middle = f32::midpoint(low, high);
        if along(x1, x2, middle) < time {
            low = middle;
        } else {
            high = middle;
        }
    }
    along(y1, y2, f32::midpoint(low, high))
}
