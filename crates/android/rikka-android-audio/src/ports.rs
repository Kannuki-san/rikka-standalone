use rikka_android_interfaces::android::hardware::audio::core::AudioRoute;
use rikka_android_interfaces::android::media::audio::common::{
    AudioChannelLayout, AudioDevice, AudioDeviceAddress, AudioDeviceDescription, AudioDeviceType,
    AudioFormatDescription, AudioFormatType, AudioIoFlags, AudioPort, AudioPortConfig,
    AudioPortDeviceExt, AudioPortExt, AudioPortMixExt, AudioPortMixExtUseCase, AudioProfile,
    AudioSource, AudioStreamType, Int, PcmType,
};

pub(crate) const RATE: i32 = 48_000;
pub(crate) const SPEAKER: i32 = 1;
pub(crate) const MICROPHONE: i32 = 2;
pub(crate) const OUTPUT: i32 = 3;
pub(crate) const INPUT: i32 = 4;
/// The numbers of what is made later begin here.
pub(crate) const FIRST_FREE: i32 = 100;

const MONO: i32 = 1;
const STEREO: i32 = 3;
const PRIMARY: i32 = 1 << 1;
const FAST: i32 = 1 << 2;
const IS_DEFAULT_DEVICE: i32 = 1;

fn float() -> AudioFormatDescription {
    AudioFormatDescription {
        r#type: AudioFormatType::PCM,
        pcm: PcmType::FLOAT_32_BIT,
        encoding: Some(String::new()),
    }
}

fn device(number: i32, name: &str, kind: AudioDeviceType, flags: AudioIoFlags) -> AudioPort {
    AudioPort {
        id: number,
        name: Some(name.to_owned()),
        flags: Some(flags),
        ext: Some(AudioPortExt::Device(Some(AudioPortDeviceExt {
            device: Some(AudioDevice {
                r#type: Some(AudioDeviceDescription {
                    r#type: kind,
                    connection: Some(String::new()),
                }),
                address: Some(AudioDeviceAddress::Id(Some(String::new()))),
            }),
            flags: IS_DEFAULT_DEVICE,
            ..AudioPortDeviceExt::default()
        }))),
        ..AudioPort::default()
    }
}

fn mix(number: i32, name: &str, layouts: &[i32], flags: AudioIoFlags) -> AudioPort {
    const ONE: i32 = 1;
    AudioPort {
        id: number,
        name: Some(name.to_owned()),
        profiles: vec![AudioProfile {
            name: Some(String::new()),
            format: Some(float()),
            channel_masks: layouts
                .iter()
                .copied()
                .map(AudioChannelLayout::LayoutMask)
                .collect(),
            sample_rates: vec![RATE],
            ..AudioProfile::default()
        }],
        flags: Some(flags),
        ext: Some(AudioPortExt::Mix(Some(AudioPortMixExt {
            usecase: Some(AudioPortMixExtUseCase::Unspecified(false)),
            max_open_stream_count: ONE,
            max_active_stream_count: ONE,
            ..AudioPortMixExt::default()
        }))),
        ..AudioPort::default()
    }
}

/// The devices, and the ways in and out of the sound server.
pub(crate) fn ports() -> Vec<AudioPort> {
    vec![
        device(
            SPEAKER,
            "Speaker",
            AudioDeviceType::OUT_SPEAKER,
            AudioIoFlags::Output(0),
        ),
        device(
            MICROPHONE,
            "Microphone",
            AudioDeviceType::IN_MICROPHONE,
            AudioIoFlags::Input(0),
        ),
        mix(
            OUTPUT,
            "primary output",
            &[STEREO],
            AudioIoFlags::Output(PRIMARY | FAST),
        ),
        mix(
            INPUT,
            "primary input",
            &[MONO, STEREO],
            AudioIoFlags::Input(0),
        ),
    ]
}

pub(crate) fn routes() -> Vec<AudioRoute> {
    let route = |from: i32, to: i32| AudioRoute {
        source_port_ids: vec![from],
        sink_port_id: to,
        is_exclusive: false,
    };
    vec![route(OUTPUT, SPEAKER), route(MICROPHONE, INPUT)]
}

/// How a port is used when nobody says how.
pub(crate) fn usual_config(port: &AudioPort) -> AudioPortConfig {
    let profile = port.profiles.first();
    let ext = match &port.ext {
        Some(AudioPortExt::Mix(mix)) => {
            let usecase = match port.flags {
                Some(AudioIoFlags::Input(_)) => {
                    AudioPortMixExtUseCase::Source(AudioSource::DEFAULT)
                }
                _ => AudioPortMixExtUseCase::Stream(AudioStreamType::INVALID),
            };
            Some(AudioPortExt::Mix(mix.clone().map(|mix| AudioPortMixExt {
                usecase: Some(usecase),
                ..mix
            })))
        }
        ext => ext.clone(),
    };
    AudioPortConfig {
        id: 0,
        port_id: port.id,
        sample_rate: profile
            .and_then(|profile| profile.sample_rates.first())
            .map(|value| Int { value: *value }),
        channel_mask: profile.and_then(|profile| profile.channel_masks.last().cloned()),
        format: profile.and_then(|profile| profile.format.clone()),
        gain: None,
        flags: port.flags.clone(),
        ext,
    }
}

pub(crate) fn layout_of(config: &AudioPortConfig) -> Option<i32> {
    match config.channel_mask {
        Some(AudioChannelLayout::LayoutMask(layout)) => Some(layout),
        _ => None,
    }
}

/// Whether a port can do what is asked, and all of it was said.
pub(crate) fn fits(port: &AudioPort, wanted: &AudioPortConfig) -> bool {
    let is_device = matches!(port.ext, Some(AudioPortExt::Device(_)));
    let Some(profile) = port.profiles.first() else {
        return is_device;
    };
    let has_rate = wanted
        .sample_rate
        .as_ref()
        .is_some_and(|rate| profile.sample_rates.contains(&rate.value));
    let layout = layout_of(wanted);
    let has_layout = profile.channel_masks.iter().any(
        |known| matches!(known, AudioChannelLayout::LayoutMask(known) if Some(*known) == layout),
    );
    let has_format = match (&wanted.format, &profile.format) {
        (Some(wanted), Some(known)) => wanted.r#type == known.r#type && wanted.pcm == known.pcm,
        _ => false,
    };
    has_rate && has_layout && has_format && wanted.flags.is_some()
}
