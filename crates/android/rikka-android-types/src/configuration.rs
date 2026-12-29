use crate::Rect;
use crate::codec::parcelables;
use crate::codecs::{Always, Bool, Float, Int, Maybe, Text8};

parcelables! {
    #[derive(PartialEq)]
    LocaleList {
        /// Language tags with commas between them.
        tags: Text8,
    }

    #[derive(PartialEq)]
    WindowConfiguration {
        bounds: Always<Rect>,
        app_bounds: Maybe<Rect>,
        max_bounds: Always<Rect>,
        windowing_mode: Int,
        activity_type: Int,
        always_on_top: Int,
        rotation: Int,
        display_rotation: Int,
    }

    /// Everything about the device and its settings that resources depend on.
    #[derive(PartialEq)]
    Configuration {
        font_scale: Float,
        country_code: Int,
        network_code: Int,
        locales: Maybe<LocaleList>,
        has_user_locale: Bool,
        touchscreen: Int,
        keyboard: Int,
        keyboard_hidden: Int,
        hard_keyboard_hidden: Int,
        navigation: Int,
        navigation_hidden: Int,
        orientation: Int,
        screen_layout: Int,
        color_mode: Int,
        ui_mode: Int,
        screen_width_dp: Int,
        screen_height_dp: Int,
        smallest_screen_width_dp: Int,
        density_dpi: Int,
        compat_screen_width_dp: Int,
        compat_screen_height_dp: Int,
        compat_smallest_screen_width_dp: Int,
        window: Always<WindowConfiguration>,
        assets_sequence: Int,
        sequence: Int,
        font_weight_adjustment: Int,
        grammatical_gender: Int,
    }
}
