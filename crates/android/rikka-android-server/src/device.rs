use rikka_android_package::Selection;
use rikka_android_types::{Configuration, LocaleList, Rect, WindowConfiguration};

const MEDIUM_DENSITY: i32 = 160;
const SDK: i32 = 37;

const TOUCHSCREEN_FINGER: i32 = 3;
const KEYBOARD_QWERTY: i32 = 2;
const KEYBOARD_VISIBLE: i32 = 1;
const NAVIGATION_NONE: i32 = 1;
const ORIENTATION_PORTRAIT: i32 = 1;
const ORIENTATION_LANDSCAPE: i32 = 2;
const LAYOUT_NOT_LONG: i32 = 0x10;
const LAYOUT_LEFT_TO_RIGHT: i32 = 0x40;
const LAYOUT_NOT_ROUND: i32 = 0x100;
const UI_NORMAL: i32 = 0x01;
const UI_DAY: i32 = 0x10;
const UI_NIGHT: i32 = 0x20;
const COLORS_STANDARD: i32 = 0x1 | 0x4;
pub(crate) const FREEFORM: i32 = 5;
pub(crate) const STANDARD_ACTIVITY: i32 = 1;

/// The device apps believe to run on: the desktop as they understand it.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub width: i32,
    pub height: i32,
    /// Dots per inch as Android counts them, 160 where one dp is one pixel.
    pub density: i32,
    pub refresh_rate: f32,
    /// Language tags, best first.
    pub languages: Vec<String>,
    pub is_night: bool,
    pub font_scale: f32,
}

impl Device {
    /// The release of Android the services speak.
    pub const SDK: i32 = SDK;

    /// The density of a screen that shows this many pixels for each of a program.
    #[must_use]
    pub fn density_at(scale: f64) -> i32 {
        (f64::from(MEDIUM_DENSITY) * scale).round() as i32
    }

    /// The configuration of a window of this size in pixels.
    pub(crate) fn configuration(&self, width: i32, height: i32) -> Configuration {
        let to_dp = |pixels: i32| pixels * MEDIUM_DENSITY / self.density;
        let (width_dp, height_dp) = (to_dp(width), to_dp(height));
        let smallest = width_dp.min(height_dp);
        let size_class = match smallest {
            720.. => 4,
            480.. => 3,
            320.. => 2,
            _ => 1,
        };
        Configuration {
            font_scale: self.font_scale,
            locales: Some(LocaleList {
                tags: Some(self.languages.join(",")),
            }),
            touchscreen: TOUCHSCREEN_FINGER,
            keyboard: KEYBOARD_QWERTY,
            keyboard_hidden: KEYBOARD_VISIBLE,
            hard_keyboard_hidden: KEYBOARD_VISIBLE,
            navigation: NAVIGATION_NONE,
            navigation_hidden: KEYBOARD_VISIBLE,
            orientation: match width > height {
                true => ORIENTATION_LANDSCAPE,
                false => ORIENTATION_PORTRAIT,
            },
            screen_layout: size_class | LAYOUT_NOT_LONG | LAYOUT_LEFT_TO_RIGHT | LAYOUT_NOT_ROUND,
            color_mode: COLORS_STANDARD,
            ui_mode: UI_NORMAL | if self.is_night { UI_NIGHT } else { UI_DAY },
            screen_width_dp: width_dp,
            screen_height_dp: height_dp,
            smallest_screen_width_dp: smallest,
            density_dpi: self.density,
            compat_screen_width_dp: width_dp,
            compat_screen_height_dp: height_dp,
            compat_smallest_screen_width_dp: smallest,
            window: WindowConfiguration {
                bounds: Rect::of_size(width, height),
                app_bounds: Some(Rect::of_size(width, height)),
                max_bounds: Rect::of_size(width, height),
                windowing_mode: FREEFORM,
                activity_type: STANDARD_ACTIVITY,
                always_on_top: 1,
                rotation: 0,
                display_rotation: 0,
            },
            assets_sequence: 1,
            sequence: 1,
            ..Configuration::default()
        }
    }

    /// What decides between the values of an app's resources.
    pub(crate) fn selection(&self) -> Selection {
        let languages = self.languages.iter().map(|tag| {
            let mut parts = tag.split('-');
            let language = parts.next().unwrap_or_default().to_owned();
            let region = parts.find(|part| part.len() == 2).map(str::to_owned);
            (language, region)
        });
        Selection {
            languages: languages.collect(),
            density: self.density as u16,
            sdk: SDK as u16,
            is_night: self.is_night,
        }
    }
}
