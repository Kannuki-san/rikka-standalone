use libspa::param::ParamType;
use libspa::param::audio::{AudioFormat, AudioInfoRaw};
use libspa::sys;
use libspa::utils::SpaTypes;
use rikka_nt_com::Outcome;
use rikka_nt_kernel::subsystem::User;

use crate::result::UNSUPPORTED_FORMAT;

const TAG_INTEGER: u16 = 1;
const TAG_FLOAT: u16 = 3;
const TAG_EXTENSIBLE: u16 = 0xfffe;
const EXTRA_LEN: u16 = 22;
const KIND_END: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];

const CHANNELS: [u32; 18] = [
    sys::SPA_AUDIO_CHANNEL_FL,
    sys::SPA_AUDIO_CHANNEL_FR,
    sys::SPA_AUDIO_CHANNEL_FC,
    sys::SPA_AUDIO_CHANNEL_LFE,
    sys::SPA_AUDIO_CHANNEL_RL,
    sys::SPA_AUDIO_CHANNEL_RR,
    sys::SPA_AUDIO_CHANNEL_FLC,
    sys::SPA_AUDIO_CHANNEL_FRC,
    sys::SPA_AUDIO_CHANNEL_RC,
    sys::SPA_AUDIO_CHANNEL_SL,
    sys::SPA_AUDIO_CHANNEL_SR,
    sys::SPA_AUDIO_CHANNEL_TC,
    sys::SPA_AUDIO_CHANNEL_TFL,
    sys::SPA_AUDIO_CHANNEL_TFC,
    sys::SPA_AUDIO_CHANNEL_TFR,
    sys::SPA_AUDIO_CHANNEL_TRL,
    sys::SPA_AUDIO_CHANNEL_TRC,
    sys::SPA_AUDIO_CHANNEL_TRR,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sample {
    Byte,
    Short,
    Packed24,
    Integer,
    Float,
    Double,
}

impl Sample {
    fn new(tag: u16, bits: u16) -> Option<Self> {
        Some(match (tag, bits) {
            (TAG_INTEGER, 8) => Self::Byte,
            (TAG_INTEGER, 16) => Self::Short,
            (TAG_INTEGER, 24) => Self::Packed24,
            (TAG_INTEGER, 32) => Self::Integer,
            (TAG_FLOAT, 32) => Self::Float,
            (TAG_FLOAT, 64) => Self::Double,
            _ => return None,
        })
    }

    fn bits(self) -> u16 {
        match self {
            Self::Byte => 8,
            Self::Short => 16,
            Self::Packed24 => 24,
            Self::Integer | Self::Float => 32,
            Self::Double => 64,
        }
    }

    pub(crate) fn silence(self) -> u8 {
        if self == Self::Byte { 0x80 } else { 0 }
    }

    fn tag(self) -> u16 {
        match self {
            Self::Float | Self::Double => TAG_FLOAT,
            _ => TAG_INTEGER,
        }
    }

    fn host(self) -> AudioFormat {
        match self {
            Self::Byte => AudioFormat::U8,
            Self::Short => AudioFormat::S16LE,
            Self::Packed24 => AudioFormat::S24LE,
            Self::Integer => AudioFormat::S32LE,
            Self::Float => AudioFormat::F32LE,
            Self::Double => AudioFormat::F64LE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) sample: Sample,
    pub(crate) channels: u16,
    pub(crate) rate: u32,
    mask: u32,
}

fn usual_mask(channels: u16) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x33,
        5 => 0x37,
        6 => 0x3f,
        7 => 0x70f,
        8 => 0x63f,
        channels => (1 << u32::from(channels).min(31)) - 1,
    }
}

impl Format {
    pub(crate) fn mixing(rate: u32, channels: u16) -> Self {
        Self {
            sample: Sample::Float,
            channels,
            rate,
            mask: usual_mask(channels),
        }
    }

    pub(crate) fn read(at: User<u8>) -> Outcome<Self> {
        const MOST_CHANNELS: u16 = 32;
        const RATES: std::ops::RangeInclusive<u32> = 1_000..=768_000;
        let [tag, channels]: [u16; 2] = at.cast().read()?;
        let rate: u32 = at.byte_offset(4).cast().read()?;
        let bits: u16 = at.byte_offset(14).cast().read()?;
        let (tag, mask) = if tag == TAG_EXTENSIBLE {
            let mask: u32 = at.byte_offset(20).cast().read()?;
            (at.byte_offset(24).cast().read()?, mask)
        } else {
            (tag, usual_mask(channels))
        };
        let sample = Sample::new(tag, bits).ok_or(UNSUPPORTED_FORMAT)?;
        if channels == 0 || channels > MOST_CHANNELS || !RATES.contains(&rate) {
            return Err(UNSUPPORTED_FORMAT);
        }
        Ok(Self {
            sample,
            channels,
            rate,
            mask,
        })
    }

    pub(crate) fn mask(self) -> u32 {
        self.mask
    }

    pub(crate) fn frame_len(self) -> usize {
        usize::from(self.sample.bits() / 8) * usize::from(self.channels)
    }

    pub(crate) fn bytes_per_second(self) -> u64 {
        u64::from(self.rate) * self.frame_len() as u64
    }

    pub(crate) fn to_bytes(self) -> Vec<u8> {
        let bits = self.sample.bits();
        let mut bytes = Vec::new();
        bytes.extend(TAG_EXTENSIBLE.to_le_bytes());
        bytes.extend(self.channels.to_le_bytes());
        bytes.extend(self.rate.to_le_bytes());
        bytes.extend((self.bytes_per_second() as u32).to_le_bytes());
        bytes.extend((self.frame_len() as u16).to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(EXTRA_LEN.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(self.mask.to_le_bytes());
        bytes.extend(self.sample.tag().to_le_bytes());
        bytes.extend(KIND_END);
        bytes
    }

    pub(crate) fn to_pod(self) -> Vec<u8> {
        let mut info = AudioInfoRaw::new();
        info.set_format(self.sample.host());
        info.set_rate(self.rate);
        info.set_channels(self.channels.into());
        let mut position = [sys::SPA_AUDIO_CHANNEL_UNKNOWN; sys::SPA_AUDIO_MAX_CHANNELS as usize];
        if self.channels == 1 {
            position[0] = sys::SPA_AUDIO_CHANNEL_MONO;
        } else {
            let named = CHANNELS.iter().enumerate();
            let named = named.filter(|(bit, _)| self.mask >> bit & 1 != 0);
            let places = position.iter_mut().take(self.channels.into());
            for (place, (_, channel)) in places.zip(named) {
                *place = *channel;
            }
        }
        info.set_position(position);
        rikka_pipewire::object(
            SpaTypes::ObjectParamFormat,
            ParamType::EnumFormat,
            info.into(),
        )
    }
}
