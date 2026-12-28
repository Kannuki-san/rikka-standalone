mod codec;
mod copy;
mod decoder;
mod engine;
mod feed;
mod filters;
mod format;
mod processor;
mod session;

pub(crate) use codec::VP9_DECODING;
pub(crate) use copy::Decoded;
pub(crate) use decoder::Names;
pub(crate) use engine::{Engine, Vp9Feature, find};
pub(crate) use feed::{
    DESCRIPTION_LEN, Feed, Given, SLICES_LEN, Task, configuration, profiles, ways,
};
pub(crate) use filters::{FILTERS, LEVELS, tuning};
pub(crate) use format::{Format, format_support, processed};
pub(crate) use processor::{Background, Blend, Layer, Processor, Side, intersection};

pub(crate) fn screen_light() -> rikka_nt_video::Light {
    let screen = crate::swapchain::screen().map(|screen| screen.light());
    screen
        .filter(|light| light.is_high)
        .map_or_else(rikka_nt_video::Light::default, |light| {
            rikka_nt_video::Light {
                white: light.white,
                ..rikka_nt_video::Light::default()
            }
        })
}
