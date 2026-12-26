use rikka_simd::{Simd, Vector, Widen};

pub(super) const ROOM: usize = 32;
const PIXELS: usize = 8;
const EVEN_CHANNELS: u32 = 0x00ff_00ff;
const COLORS: u32 = 0x00ff_ffff;

#[derive(Clone, Copy)]
pub(super) struct Tint<S: Simd> {
    even: S::U16x16,
    odd: S::U16x16,
}

impl<S: Simd> Tint<S> {
    #[inline(always)]
    pub(super) fn new(_: S, color: u32) -> Self {
        let color = S::U32x8::splat(color);
        Self {
            even: even::<S>(color),
            odd: even::<S>(color >> 8),
        }
    }

    #[inline(always)]
    pub(super) fn lay(&self, coverage: &[u8], below: &mut [u32]) {
        for (at, below) in below.chunks_mut(PIXELS).enumerate() {
            let covers = S::U8x32::load(&coverage[at * PIXELS..]);
            let covers = covers.widen_low().widen_low();
            let was = S::U32x8::load_partial(below);
            self.mix(covers, was).store_partial(below);
        }
    }

    #[inline(always)]
    fn mix(&self, covers: S::U32x8, below: S::U32x8) -> S::U32x8 {
        let by: S::U16x16 = (covers | covers << 16).reinterpret();
        let rest = S::U16x16::splat(u8::MAX.into()) - by;
        let first = mixed::<S>(self.even * by, even::<S>(below) * rest);
        let second = mixed::<S>(self.odd * by, even::<S>(below >> 8) * rest);
        let is_bare = covers.simd_eq(S::U32x8::splat(0));
        S::U32x8::select(
            is_bare,
            below,
            (first | second << 8) & S::U32x8::splat(COLORS),
        )
    }
}

#[inline(always)]
fn mixed<S: Simd>(above: S::U16x16, below: S::U16x16) -> S::U32x8 {
    const HALF: u16 = 127;
    let sum = above + below + S::U16x16::splat(HALF);
    ((sum + S::U16x16::splat(1) + (sum >> 8)) >> 8).reinterpret()
}

#[inline(always)]
fn even<S: Simd>(pixels: S::U32x8) -> S::U16x16 {
    (pixels & S::U32x8::splat(EVEN_CHANNELS)).reinterpret()
}
