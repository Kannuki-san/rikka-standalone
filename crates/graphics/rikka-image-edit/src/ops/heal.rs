use bytemuck::{Pod, Zeroable};
use rikka_gpu::ImageFormat;

use crate::error::Result;
use crate::ops::Effect;
use crate::ops::passes::{Domain, in_premultiplied};
use crate::picture::Frame;
use crate::plane::{Plane, PlaneRef};
use crate::shader::Shader;
use crate::work::{Io, PushHeader, Work};

const GATHER: u32 = 0;
const SPREAD: u32 = 1;

const GATHER_COST: f64 = 4.0;
const SPREAD_COST: f64 = 5.0;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HealPush {
    head: PushHeader,
    coarse: PlaneRef,
}

/// Lets the colors around whatever is clear run into it, smoothly from all sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heal;

impl Heal {
    #[must_use]
    pub fn new() -> Heal {
        Heal
    }
}

impl Effect for Heal {
    fn apply(&self, work: &mut Work, frame: &Frame) -> Result<Frame> {
        in_premultiplied(work, frame, Domain::Encoded, |work, plane| {
            let mut levels = vec![plane];
            loop {
                let finest = &levels[levels.len() - 1];
                let [width, height] = finest.extent();
                if width <= 1 && height <= 1 {
                    break;
                }
                let half = [width.div_ceil(2), height.div_ceil(2)];
                let coarser = work.plane(half, ImageFormat::Rgba32Float)?;
                pass(work, GATHER, [finest, finest], &coarser, GATHER_COST)?;
                levels.push(coarser);
            }
            let mut whole = levels.pop().expect("the first level is never taken");
            while let Some(level) = levels.pop() {
                let spread = work.plane(level.extent(), level.format())?;
                pass(work, SPREAD, [&level, &whole], &spread, SPREAD_COST)?;
                whole = spread;
            }
            Ok(whole)
        })
    }

    fn scaled(&self, _factor: f32) -> Heal {
        Heal
    }
}

fn pass(
    work: &mut Work,
    mode: u32,
    [from, coarse]: [&Plane; 2],
    to: &Plane,
    cost: f64,
) -> Result<()> {
    let push = HealPush {
        head: PushHeader::new(from, to).mode(mode),
        coarse: coarse.reference(),
    };
    work.pass(Shader::Heal, push, Io::new(from, to).read(coarse), cost)
}

crate::work::push_header!(HealPush);
