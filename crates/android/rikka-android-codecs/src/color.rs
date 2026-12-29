use rikka_video::VideoColor;

use crate::params::Param;

const UNSAID: u32 = 0;
const OTHER: u32 = 0xff;

pub(crate) fn aspects(color: VideoColor) -> [u32; 4] {
    let range = match color.is_full_range {
        None => UNSAID,
        Some(true) => 1,
        Some(false) => 2,
    };
    let primaries = match color.primaries {
        2 => UNSAID,
        1 => 1,
        4 => 2,
        5 => 3,
        6 | 7 => 4,
        8 => 5,
        9 => 6,
        11 => 7,
        12 => 8,
        22 => 9,
        _ => OTHER,
    };
    let transfer = match color.transfer {
        2 => UNSAID,
        8 => 1,
        13 => 2,
        1 | 6 | 14 | 15 => 3,
        4 => 4,
        5 => 5,
        16 => 6,
        18 => 7,
        7 => 0x40,
        11 => 0x41,
        12 => 0x42,
        17 => 0x43,
        _ => OTHER,
    };
    let matrix = match color.matrix {
        2 => UNSAID,
        1 => 1,
        4 => 2,
        5 | 6 => 3,
        7 => 4,
        9 => 5,
        10 => 6,
        _ => OTHER,
    };
    [range, primaries, transfer, matrix]
}

/// Colours with what a stream leaves unsaid taken from `known`.
pub(crate) fn filled(coded: [u32; 4], known: Option<&Param>) -> [u32; 4] {
    let known = known.and_then(|known| known.words.first_chunk());
    let known: &[u32; 4] = known.unwrap_or(&[UNSAID; 4]);
    std::array::from_fn(|at| match coded[at] {
        UNSAID => known[at],
        said => said,
    })
}
