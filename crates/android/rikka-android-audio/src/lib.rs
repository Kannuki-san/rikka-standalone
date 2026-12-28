//! The sound hardware of an Android device, made of the loudspeakers and
//! microphones of the desktop. Android's own sound server drives it.

mod command;
mod desktop;
mod module;
mod ports;
mod sound;
mod stream;

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::hardware::audio::core::{
    IConfig, IConfigServer, IModuleServer, SurroundSoundConfig,
};
use rikka_android_interfaces::android::hardware::audio::effect::{IFactory, IFactoryServer};
use rikka_android_interfaces::android::media::audio::common::AudioHalEngineConfig;
use rikka_android_interfaces::android::media::audio::{
    IHalAdapterVendorExtension, IHalAdapterVendorExtensionServer,
};

pub use crate::desktop::DesktopSound;
pub use crate::sound::{Format, Player, Recorder, Sound};

/// The services the sound server looks for, by name.
pub fn services(sound: impl Sound) -> [(&'static str, Binder); 4] {
    [
        (
            "android.hardware.audio.core.IModule/default",
            Binder::new(IModuleServer(module::Module::new(Box::new(sound)))),
        ),
        (
            "android.hardware.audio.core.IConfig/default",
            Binder::new(IConfigServer(Config)),
        ),
        (
            "android.media.audio.IHalAdapterVendorExtension/default",
            Binder::new(IHalAdapterVendorExtensionServer(Extension)),
        ),
        (
            "android.hardware.audio.effect.IFactory/default",
            Binder::new(IFactoryServer(Effects)),
        ),
    ]
}

/// Settings only a maker of devices knows, of which there are none.
struct Extension;

impl IHalAdapterVendorExtension for Extension {}

struct Config;

impl IConfig for Config {
    const INTERFACE_VERSION: i32 = 4;

    fn get_surround_sound_config(&self, _: Caller) -> Result<Option<SurroundSoundConfig>> {
        Ok(Some(SurroundSoundConfig::default()))
    }

    /// Without strategies of its own the sound server uses those Android has.
    fn get_engine_config(&self, _: Caller) -> Result<Option<AudioHalEngineConfig>> {
        const NO_STRATEGY: i32 = -1;
        Ok(Some(AudioHalEngineConfig {
            default_product_strategy_id: NO_STRATEGY,
            ..AudioHalEngineConfig::default()
        }))
    }
}

/// Effects in hardware, of which there are none.
struct Effects;

impl IFactory for Effects {
    const INTERFACE_VERSION: i32 = 4;
}
