//! Brings decoded sound into the formats programs take, and reads how AAC says
//! what it is.

/// How a sample of sound lies in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    Float,
    Pcm16,
}

impl SampleFormat {
    #[must_use]
    pub fn bytes(self) -> u32 {
        match self {
            Self::Float => 4,
            Self::Pcm16 => 2,
        }
    }

    fn append(self, bytes: &mut Vec<u8>, sample: f32) {
        match self {
            Self::Float => bytes.extend(sample.to_le_bytes()),
            Self::Pcm16 => {
                let sample = (sample * 32768.0).round_ties_even();
                bytes.extend((sample.clamp(-32768.0, 32767.0) as i16).to_le_bytes());
            }
        }
    }
}

/// Which speakers so many channels are for.
#[must_use]
pub fn speakers(channels: u32) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x107,
        5 => 0x37,
        6 => 0x3f,
        7 => 0x13f,
        8 => 0xff,
        _ => 0,
    }
}

fn shares(channels: usize) -> Vec<[f32; 2]> {
    const CENTER: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let speakers = speakers(channels as u32);
    let mut shares: Vec<_> = (0..u32::BITS)
        .filter(|speaker| speakers >> speaker & 1 != 0)
        .map(|speaker| match speaker {
            0 => [1.0, 0.0],
            1 => [0.0, 1.0],
            2 => [CENTER, CENTER],
            4 | 6 | 9 => [CENTER, 0.0],
            5 | 7 | 10 => [0.0, CENTER],
            8 => [0.5, 0.5],
            _ => [0.0, 0.0],
        })
        .collect();
    shares.resize(channels, [0.0, 0.0]);
    let sum: f32 = shares.iter().map(|share| share[0]).sum();
    for share in &mut shares {
        *share = share.map(|part| part / sum.max(1.0));
    }
    shares
}

/// Lays samples of separate channels side by side. Two channels are mixed from
/// more; a single one is repeated.
#[must_use]
pub fn interleave(channels: &[&[f32]], wanted: usize, format: SampleFormat) -> Vec<u8> {
    let frames = channels.iter().map(|channel| channel.len()).min();
    let frames = frames.unwrap_or(0);
    let mut bytes = Vec::with_capacity(frames * wanted * format.bytes() as usize);
    if wanted == 2 && channels.len() > 2 {
        let shares = shares(channels.len());
        for frame in 0..frames {
            for side in 0..2 {
                let parts = channels.iter().zip(&shares);
                let sample = parts.map(|(channel, share)| channel[frame] * share[side]);
                format.append(&mut bytes, sample.sum());
            }
        }
        return bytes;
    }
    for frame in 0..frames {
        for channel in 0..wanted {
            let channel = channels.get(channel).or(channels.last());
            format.append(&mut bytes, channel.map_or(0.0, |channel| channel[frame]));
        }
    }
    bytes
}

const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// Describes plain AAC, as its decoder is told of the sound.
#[must_use]
pub fn aac_configuration(rate: u32, channels: u32) -> Vec<u8> {
    const LOW_COMPLEXITY: u16 = 2;
    const EIGHT_CHANNELS: u16 = 7;
    let place = RATES.iter().position(|known| *known <= rate);
    let place = place.unwrap_or(RATES.len() - 1) as u16;
    let channels = if channels == 8 {
        EIGHT_CHANNELS
    } else {
        channels as u16
    };
    (LOW_COMPLEXITY << 11 | place << 7 | channels << 3)
        .to_be_bytes()
        .to_vec()
}

/// What comes after the usual description of a wave for AAC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AacDescription<'a> {
    /// How its frames are wrapped: not at all, for transfer (1), with their
    /// description in between (2) or for broadcasts (3).
    pub payload: u16,
    pub configuration: &'a [u8],
}

impl<'a> AacDescription<'a> {
    #[must_use]
    pub fn read(bytes: &'a [u8]) -> Self {
        const LEN: usize = 12;
        match bytes.split_at_checked(LEN) {
            Some((head, configuration)) => Self {
                payload: u16::from_le_bytes([head[0], head[1]]),
                configuration,
            },
            None => Self {
                payload: 0,
                configuration: &[],
            },
        }
    }
}
