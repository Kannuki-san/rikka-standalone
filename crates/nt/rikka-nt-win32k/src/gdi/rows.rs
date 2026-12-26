use super::surface::RasterOperation;

#[derive(Clone, Copy, Debug)]
pub(super) enum Pattern<'a> {
    Solid(u32),
    Row(&'a [u32]),
}

fn change(source: &[u32], below: &mut [u32], mix: impl Fn(u32, u32) -> u32) {
    for (below, source) in below.iter_mut().zip(source) {
        *below = mix(*source, *below);
    }
}

fn change_alone(below: &mut [u32], mix: impl Fn(u32) -> u32) {
    for below in below {
        *below = mix(*below);
    }
}

pub(super) fn combine(
    operation: RasterOperation,
    pattern: Pattern<'_>,
    source: &[u32],
    below: &mut [u32],
) {
    match operation.0 {
        0x00 => below.fill(0),
        0x11 => change(source, below, |source, below| !(source | below)),
        0x22 => change(source, below, |source, below| !source & below),
        0x33 => change(source, below, |source, _| !source),
        0x44 => change(source, below, |source, below| source & !below),
        0x55 => change_alone(below, |below| !below),
        0x66 => change(source, below, |source, below| source ^ below),
        0x77 => change(source, below, |source, below| !(source & below)),
        0x88 => change(source, below, |source, below| source & below),
        0x99 => change(source, below, |source, below| !(source ^ below)),
        0xaa => {}
        0xbb => change(source, below, |source, below| !source | below),
        0xcc => below.copy_from_slice(&source[..below.len()]),
        0xdd => change(source, below, |source, below| source | !below),
        0xee => change(source, below, |source, below| source | below),
        0xff => below.fill(u32::MAX),
        code => match pattern {
            Pattern::Solid(pattern) => mix(code, source, below, |_| pattern),
            Pattern::Row(row) => {
                let row = &row[..below.len()];
                mix(code, source, below, |index| row[index]);
            }
        },
    }
}

pub(super) fn combine_alone(operation: RasterOperation, pattern: u32, below: &mut [u32]) {
    match operation.0 {
        0x00 => below.fill(0),
        0x55 => change_alone(below, |below| !below),
        0x5a => change_alone(below, |below| pattern ^ below),
        0xaa => {}
        0xf0 => below.fill(pattern),
        0xff => below.fill(u32::MAX),
        code => mix(code, &[], below, |_| pattern),
    }
}

fn mix(code: u8, source: &[u32], below: &mut [u32], pattern: impl Fn(usize) -> u32) {
    let whole = |bit: u32| if code >> bit & 1 != 0 { u32::MAX } else { 0 };
    let set: [u32; 8] = std::array::from_fn(|bit| whole(bit as u32));
    let uses_source = RasterOperation(code).uses_source();
    let choose = |by: u32, one: u32, other: u32| by & one | !by & other;
    if !uses_source {
        for (index, below) in below.iter_mut().enumerate() {
            let with = choose(*below, set[5], set[4]);
            let without = choose(*below, set[1], set[0]);
            *below = choose(pattern(index), with, without);
        }
        return;
    }
    let source = &source[..below.len()];
    for (index, below) in below.iter_mut().enumerate() {
        let (source, below_was) = (source[index], *below);
        let part = |at: usize| {
            choose(
                source,
                choose(below_was, set[at + 3], set[at + 2]),
                choose(below_was, set[at + 1], set[at]),
            )
        };
        *below = choose(pattern(index), part(4), part(0));
    }
}

fn divided(number: u16) -> u16 {
    number.wrapping_add(1).wrapping_add(number >> 8) >> 8
}

const LANES: usize = 16;
const PIXELS: usize = LANES / 4;

fn change_channels(
    above: &[u32],
    below: &mut [u32],
    mix: impl Fn([u16; LANES], [u16; LANES]) -> [u16; LANES],
) {
    let apply = |above: [u32; PIXELS], below: [u32; PIXELS]| -> [u32; PIXELS] {
        gather(mix(spread(above), spread(below)))
    };
    let (above_groups, above_rest) = above[..below.len()].as_chunks::<PIXELS>();
    let (below_groups, below_rest) = below.as_chunks_mut::<PIXELS>();
    for (below, above) in below_groups.iter_mut().zip(above_groups) {
        *below = apply(*above, *below);
    }
    if below_rest.is_empty() {
        return;
    }
    let mut last = [[0; PIXELS]; 2];
    last[0][..above_rest.len()].copy_from_slice(above_rest);
    last[1][..below_rest.len()].copy_from_slice(below_rest);
    let mixed = apply(last[0], last[1]);
    below_rest.copy_from_slice(&mixed[..below_rest.len()]);
}

fn spread(pixels: [u32; PIXELS]) -> [u16; LANES] {
    std::array::from_fn(|channel| {
        let pixel = pixels[channel / 4];
        (pixel >> (channel % 4 * 8) & 0xff) as u16
    })
}

fn gather(channels: [u16; LANES]) -> [u32; PIXELS] {
    std::array::from_fn(|pixel| {
        let at = pixel * 4;
        let bytes = [at, at + 1, at + 2, at + 3].map(|channel| channels[channel] as u8);
        u32::from_le_bytes(bytes)
    })
}

pub(super) fn blend(constant: u8, has_alpha: bool, above: &[u32], below: &mut [u32]) {
    const HALF: u16 = 127;
    let constant = u16::from(constant);
    change_channels(above, below, |above, below| {
        std::array::from_fn(|channel| {
            let alpha = if has_alpha { above[channel | 3] } else { 255 };
            let cover = divided(alpha * constant + HALF);
            let own = divided(above[channel] * constant);
            (own + divided(below[channel] * (255 - cover))).min(255)
        })
    });
}
