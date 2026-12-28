//! Colours as pictures are adjusted when they are stretched.

/// `COLORADJUSTMENT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Adjustment {
    pub len: u16,
    pub flags: u16,
    pub illuminant: u16,
    /// Of red, green and blue; 10000 leaves them as they are.
    pub gamma: [u16; 3],
    /// Up to which light everything is black, and from which on white.
    pub black: u16,
    pub white: u16,
    pub contrast: i16,
    pub brightness: i16,
    pub colorfulness: i16,
    pub tint: i16,
}

const WHOLE: u16 = 10_000;

impl Default for Adjustment {
    fn default() -> Self {
        Self {
            len: size_of::<Self>() as u16,
            flags: 0,
            illuminant: 0,
            gamma: [WHOLE; 3],
            black: 0,
            white: WHOLE,
            contrast: 0,
            brightness: 0,
            colorfulness: 0,
            tint: 0,
        }
    }
}

impl Adjustment {
    const NEGATIVE: u16 = 1;
    const LOGARITHMIC: u16 = 2;

    /// Whether every value is within what it may be.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        const MOST_ILLUMINANT: u16 = 8;
        let is_percentage = |value: i16| (-100..=100).contains(&value);
        self.len as usize == size_of::<Self>()
            && self.flags & !(Self::NEGATIVE | Self::LOGARITHMIC) == 0
            && self.illuminant <= MOST_ILLUMINANT
            && self
                .gamma
                .iter()
                .all(|gamma| (2_500..=65_000).contains(gamma))
            && self.black <= 4_000
            && (6_000..=WHOLE).contains(&self.white)
            && [self.contrast, self.brightness, self.colorfulness, self.tint]
                .into_iter()
                .all(is_percentage)
    }

    /// Whether it leaves every colour as it is.
    #[must_use]
    pub fn is_usual(&self) -> bool {
        let usual = Self {
            illuminant: self.illuminant,
            ..Self::default()
        };
        *self == usual
    }

    /// A colour of three channels after the adjustment.
    #[must_use]
    pub fn apply(&self, color: [u8; 3]) -> [u8; 3] {
        const WEIGHTS: [f32; 3] = [0.299, 0.587, 0.114];
        let part = |value: u16| f32::from(value) / f32::from(WHOLE);
        let percent = |value: i16| f32::from(value) / 100.0;
        let (black, white) = (part(self.black), part(self.white));
        let mut channels = [0.0; 3];
        for ((channel, given), gamma) in channels.iter_mut().zip(color).zip(self.gamma) {
            let mut light = f32::from(given) / 255.0;
            if self.flags & Self::NEGATIVE != 0 {
                light = 1.0 - light;
            }
            light = ((light - black) / (white - black)).clamp(0.0, 1.0);
            light = light.powf(part(gamma));
            if self.flags & Self::LOGARITHMIC != 0 {
                light = (1.0 + 9.0 * light).log10();
            }
            light = (light - 0.5) * (1.0 + percent(self.contrast)) + 0.5;
            *channel = light + percent(self.brightness) / 2.0;
        }
        let grey: f32 = channels
            .iter()
            .zip(WEIGHTS)
            .map(|(light, weight)| light * weight)
            .sum();
        let tint = percent(self.tint) / 2.0;
        let shift = [tint, -tint, 0.0];
        let mut adjusted = [0; 3];
        for ((to, light), shift) in adjusted.iter_mut().zip(channels).zip(shift) {
            let light = grey + (light - grey) * (1.0 + percent(self.colorfulness)) + shift;
            *to = (light.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        adjusted
    }
}
