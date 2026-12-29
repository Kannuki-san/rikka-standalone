use rikka_android_types::ActivityInfo;

use crate::Device;

const WIDTH_DP: i32 = 420;
const HEIGHT_DP: i32 = 800;
const DECORATION_DP: i32 = 96;
const IS_GAME: i32 = 1 << 25;
const CATEGORY_GAME: i32 = 0;

impl Device {
    pub(crate) fn first_size(&self, is_landscape: bool) -> (i32, i32) {
        let to_pixels = |dp: i32| dp * self.density / 160;
        let sides = (to_pixels(WIDTH_DP), to_pixels(HEIGHT_DP));
        let (width, height) = turned(sides, is_landscape);
        (
            width.min(self.width),
            height.min(self.height - to_pixels(DECORATION_DP)),
        )
    }

    pub(crate) fn whole_size(&self, is_landscape: bool) -> (i32, i32) {
        let sides = (self.width.min(self.height), self.width.max(self.height));
        turned(sides, is_landscape)
    }

    pub(crate) fn first_size_of(&self, kept: (i32, i32)) -> (i32, i32) {
        let (width, height) = self.first_size(kept.0 > kept.1);
        let part = |side: i32, kept: i32| f64::from(side) / f64::from(kept.max(1));
        let scale = part(width, kept.0).min(part(height, kept.1));
        let side = |kept: i32| (f64::from(kept) * scale).round() as i32;
        (side(kept.0), side(kept.1))
    }
}

const fn turned(sides: (i32, i32), is_landscape: bool) -> (i32, i32) {
    match is_landscape {
        true => (sides.1, sides.0),
        false => sides,
    }
}

pub(crate) fn keeps_size(info: &ActivityInfo) -> bool {
    let application = &info.component.application;
    application.flags & IS_GAME != 0 || application.category == CATEGORY_GAME
}
