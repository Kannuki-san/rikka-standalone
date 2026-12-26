//! What a printer driver says of its paper and dots, as programs ask for it.

mod place {
    pub(super) const TECHNOLOGY: usize = 1;
    pub(super) const WIDTH: usize = 2;
    pub(super) const HEIGHT: usize = 3;
    pub(super) const DOTS_ACROSS: usize = 4;
    pub(super) const DOTS_DOWN: usize = 5;
    pub(super) const BITS: usize = 6;
    pub(super) const PLANES: usize = 7;
    pub(super) const COLORS: usize = 8;
    pub(super) const RASTER: usize = 9;
    pub(super) const PER_INCH_ACROSS: usize = 10;
    pub(super) const PER_INCH_DOWN: usize = 11;
    pub(super) const TEXT: usize = 12;
    pub(super) const ASPECT_ACROSS: usize = 16;
    pub(super) const ASPECT_DOWN: usize = 17;
    pub(super) const ASPECT: usize = 18;
    pub(super) const MARGIN_ACROSS: usize = 22;
    pub(super) const MARGIN_DOWN: usize = 23;
    pub(super) const PAPER_ACROSS: usize = 24;
    pub(super) const PAPER_DOWN: usize = 25;
}

/// How many words of `GDIINFO` count here.
pub const INFO_WORDS: usize = 26;

fn millimetres(given: i32) -> i32 {
    if given < 0 {
        (given.saturating_neg() + 500) / 1000
    } else {
        given
    }
}

/// The answer of `GetDeviceCaps`, from the `GDIINFO` of the driver.
#[must_use]
pub fn capability(info: &[i32; INFO_WORDS], index: u32) -> i32 {
    const DRIVER_VERSION: i32 = 0x4000;
    const CURVES: i32 = 511;
    const LINES: i32 = 254;
    const POLYGONS: i32 = 255;
    const CAN_ALL_COLORS: i32 = -1;
    let field = match index {
        0 => return DRIVER_VERSION,
        4 => return millimetres(info[place::WIDTH]),
        6 => return millimetres(info[place::HEIGHT]),
        16 | 18 => return CAN_ALL_COLORS,
        28 => return CURVES,
        30 => return LINES,
        32 => return POLYGONS,
        36 => return 1,
        2 => place::TECHNOLOGY,
        8 => place::DOTS_ACROSS,
        10 => place::DOTS_DOWN,
        12 => place::BITS,
        14 => place::PLANES,
        24 => place::COLORS,
        34 => place::TEXT,
        38 => place::RASTER,
        40 => place::ASPECT_ACROSS,
        42 => place::ASPECT_DOWN,
        44 => place::ASPECT,
        88 => place::PER_INCH_ACROSS,
        90 => place::PER_INCH_DOWN,
        110 => place::PAPER_ACROSS,
        111 => place::PAPER_DOWN,
        112 => place::MARGIN_ACROSS,
        113 => place::MARGIN_DOWN,
        _ => return 0,
    };
    info[field]
}

/// The size of the paper in thousandths of a millimetre.
#[must_use]
pub fn micrometres(info: &[i32; INFO_WORDS]) -> [i32; 2] {
    [info[place::WIDTH], info[place::HEIGHT]].map(|given| {
        if given < 0 {
            given.saturating_neg()
        } else {
            given.saturating_mul(1000)
        }
    })
}

/// How many numbers `DEVCAPS` has, which `gdi32.dll` keeps no room beyond.
pub const EVERYTHING_LEN: usize = 36;

/// `DEVCAPS`: everything `GetDeviceCaps` answers at once, from the answers
/// and the size of the screen or paper in thousandths of a millimetre.
#[must_use]
pub fn everything(micrometres: [i32; 2], answer: impl Fn(u32) -> i32) -> [i32; EVERYTHING_LEN] {
    const SIZE_AT: usize = 4;
    const NOTHING: u32 = 0;
    const ORDER: [u32; EVERYTHING_LEN] = [
        0, 2, 4, 6, NOTHING, NOTHING, 8, 10, 12, 14, 16, 22, 24, 38, 40, 42, 44, 88, 90, 104, 108,
        110, 111, 112, 113, 34, 116, 118, 117, 119, NOTHING, NOTHING, NOTHING, NOTHING, 120, 121,
    ];
    let mut all = [0; EVERYTHING_LEN];
    for (at, (to, index)) in all.iter_mut().zip(ORDER).enumerate() {
        if at == 0 || index != NOTHING {
            *to = answer(index);
        }
    }
    all[SIZE_AT..SIZE_AT + micrometres.len()].copy_from_slice(&micrometres);
    all
}

/// The strips a page is handed over in: each has at most `most` rows, and those
/// with nothing on them are left out. `is_blank` tells of a row.
#[must_use]
pub fn strips(height: i32, most: i32, is_blank: impl Fn(i32) -> bool) -> Vec<(i32, i32)> {
    let mut strips: Vec<(i32, i32)> = Vec::new();
    for row in (0..height).filter(|row| !is_blank(*row)) {
        match strips.last_mut() {
            Some((start, end)) if row - *start < most => *end = row + 1,
            _ => strips.push((row, row + 1)),
        }
    }
    strips
}
