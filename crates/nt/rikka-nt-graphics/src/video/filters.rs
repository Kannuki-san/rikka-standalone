use rikka_nt_video::Tuning;

pub(crate) const FILTERS: usize = 4;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Levels {
    pub(crate) least: i32,
    pub(crate) most: i32,
    pub(crate) usual: i32,
    pub(crate) step: f32,
}

const fn levels(least: i32, most: i32, usual: i32, step: f32) -> Levels {
    Levels {
        least,
        most,
        usual,
        step,
    }
}

pub(crate) const LEVELS: [Levels; FILTERS] = [
    levels(-100, 100, 0, 0.01),
    levels(0, 200, 100, 0.01),
    levels(-180, 180, 0, 1.0),
    levels(0, 300, 100, 0.01),
];

pub(crate) fn tuning(chosen: [Option<i32>; FILTERS]) -> Tuning {
    if chosen.iter().all(Option::is_none) {
        return Tuning::default();
    }
    let level = |index: usize| {
        let levels = LEVELS[index];
        let level = chosen[index].unwrap_or(levels.usual);
        level.clamp(levels.least, levels.most) as f32 * levels.step
    };
    Tuning {
        brightness: level(0),
        contrast: level(1),
        hue: level(2),
        saturation: level(3),
    }
}
