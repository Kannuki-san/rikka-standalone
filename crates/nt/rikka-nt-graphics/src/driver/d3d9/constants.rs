use rikka_nt_shader::legacy::{CLIP_PLANES, STAGES, environment};

use super::state::{State, color_of, render, stage};

pub(super) type Row = [f32; 4];

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Place {
    pub(super) corner: [f32; 2],
    pub(super) size: [f32; 2],
    pub(super) depths: [f32; 2],
}

impl Place {
    pub(super) fn back_from_screen(&self) -> [Row; 2] {
        let [x, y] = self.corner;
        let [width, height] = self.size.map(|size| size.max(1.0));
        let [near, far] = self.depths;
        let range = if far == near { 1.0 } else { far - near };
        [
            [2.0 / width, -2.0 / height, 1.0 / range, 0.0],
            [
                -1.0 - 2.0 * x / width,
                1.0 + 2.0 * y / height,
                -near / range,
                0.0,
            ],
        ]
    }

    fn shift(&self) -> Row {
        let [width, height] = self.size.map(|size| size.max(1.0));
        [1.0 / width, -1.0 / height, 0.0, 0.0]
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Switches {
    pub(super) integers: [[u32; 4]; 16],
    pub(super) conditions: u32,
}

pub(super) fn environment(
    state: &State,
    place: &Place,
    planes: &[Row; CLIP_PLANES],
    switches: &Switches,
) -> [Row; environment::ROWS as usize] {
    use environment as e;
    let mut rows = [[0.0; 4]; e::ROWS as usize];
    let real = |number: usize| state.real(number);
    let mut put = |at: u32, row: Row| rows[at as usize] = row;
    put(e::SHIFT, place.shift());
    let (start, end) = (real(render::FOG_START), real(render::FOG_END));
    let scale = if end == start {
        0.0
    } else {
        1.0 / (end - start)
    };
    let reference = (state.render[render::ALPHA_REFERENCE] & 0xff) as f32;
    put(
        e::LIMITS,
        [reference, scale, end, real(render::FOG_DENSITY)],
    );
    put(e::FOG_COLOR, color_of(state.render[render::FOG_COLOR]));
    put(
        e::POINT,
        [
            real(render::POINT_SIZE),
            real(render::LEAST_POINT_SIZE).max(1.0),
            real(render::GREATEST_POINT_SIZE),
            0.0,
        ],
    );
    let chosen =
        (0..CLIP_PLANES).filter(|index| state.render[render::CLIP_PLANES] >> index & 1 != 0);
    for (at, index) in (e::CLIP_PLANES..).zip(chosen) {
        put(at, planes[index]);
    }
    for (index, states) in (0..).zip(&state.stages[..STAGES]) {
        let part = |number: usize| f32::from_bits(states[number]);
        let matrix = stage::BUMP_MATRIX;
        put(
            e::BUMP_MATRICES + index,
            std::array::from_fn(|at| part(matrix + at)),
        );
        put(
            e::BUMP_LUMINANCE + index,
            [part(stage::BUMP_SCALE), part(stage::BUMP_OFFSET), 0.0, 0.0],
        );
    }
    for (index, row) in (0..).zip(&switches.integers) {
        put(e::INTEGERS + index, row.map(f32::from_bits));
    }
    put(
        e::CONDITIONS,
        [f32::from_bits(switches.conditions), 0.0, 0.0, 0.0],
    );
    rows
}
