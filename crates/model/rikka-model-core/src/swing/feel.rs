use serde::{Deserialize, Serialize};

use super::{Profile, SwingLimit};

/// How strands swing, in terms that do not depend on the length of a time step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feel {
    /// How often a bone, with everything that hangs from it, would swing to and fro around its
    /// posed place in a second.
    pub hertz: Profile,
    /// 0 swings on forever, 1 comes to rest without swinging past.
    pub damping: Profile,
    /// Kilograms per metre of strand.
    pub mass: Profile,
    /// The share of the scene's gravity that is felt.
    pub gravity: Profile,
    /// The share of the weight the modelled shape already holds: with 1 the strand rests as it
    /// was modelled, with 0 it sags.
    pub support: Profile,
    /// The share of the wearer's own movement the strand rides along with instead of lagging.
    pub carried: Profile,
    /// How fast still air slows the strand down, per second.
    pub air: Profile,
    /// The share of the wind that takes hold.
    pub wind: Profile,
    /// How much longer a bone may get, as a share of its length.
    pub stretch: Profile,
    /// How much shorter a bone may get, as a share of its length.
    pub squish: Profile,
}

impl Feel {
    /// The fastest swing a feel may have, per second.
    pub const MOST_HERTZ: f32 = 60.0;
    /// The most of the scene's gravity a feel may have, upwards as well as downwards.
    pub const MOST_GRAVITY: f32 = 10.0;
}

impl Default for Feel {
    fn default() -> Feel {
        Feel {
            hertz: Profile::from(2.0),
            damping: Profile::from(0.4),
            mass: Profile::from(0.2),
            gravity: Profile::from(1.0),
            support: Profile::from(1.0),
            carried: Profile::from(0.0),
            air: Profile::from(1.0),
            wind: Profile::from(1.0),
            stretch: Profile::from(0.0),
            squish: Profile::from(0.0),
        }
    }
}

/// What swings, which tells how it usually feels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SwingKind {
    LongHair,
    ShortHair,
    Skirt,
    Cape,
    Ribbon,
    Tail,
    Ears,
    Flesh,
}

impl SwingKind {
    pub const ALL: [SwingKind; 8] = [
        SwingKind::LongHair,
        SwingKind::ShortHair,
        SwingKind::Skirt,
        SwingKind::Cape,
        SwingKind::Ribbon,
        SwingKind::Tail,
        SwingKind::Ears,
        SwingKind::Flesh,
    ];

    #[must_use]
    pub fn feel(self) -> Feel {
        let usual = Feel::default();
        match self {
            Self::LongHair => Feel {
                hertz: Profile::between(1.4, 0.7),
                damping: Profile::from(0.35),
                support: Profile::between(0.9, 0.4),
                carried: Profile::from(0.1),
                air: Profile::from(1.5),
                ..usual
            },
            Self::ShortHair => Feel {
                hertz: Profile::between(4.0, 2.5),
                damping: Profile::from(0.45),
                carried: Profile::from(0.3),
                ..usual
            },
            Self::Skirt => Feel {
                hertz: Profile::between(2.2, 1.2),
                damping: Profile::from(0.5),
                carried: Profile::from(0.15),
                air: Profile::from(2.0),
                ..usual
            },
            Self::Cape => Feel {
                hertz: Profile::between(1.2, 0.6),
                damping: Profile::from(0.45),
                support: Profile::from(0.7),
                air: Profile::from(2.5),
                ..usual
            },
            Self::Ribbon => Feel {
                hertz: Profile::between(1.6, 0.7),
                damping: Profile::from(0.3),
                mass: Profile::from(0.05),
                support: Profile::from(0.5),
                air: Profile::from(3.0),
                ..usual
            },
            Self::Tail => Feel {
                hertz: Profile::between(2.0, 1.2),
                damping: Profile::from(0.45),
                mass: Profile::between(0.6, 0.2),
                ..usual
            },
            Self::Ears => Feel {
                hertz: Profile::between(5.0, 3.5),
                damping: Profile::from(0.35),
                ..usual
            },
            Self::Flesh => Feel {
                hertz: Profile::from(3.2),
                damping: Profile::from(0.25),
                mass: Profile::from(4.0),
                air: Profile::from(0.0),
                ..usual
            },
        }
    }

    #[must_use]
    pub fn limit(self) -> Option<SwingLimit> {
        let widest = match self {
            Self::LongHair | Self::Cape | Self::Ribbon => return None,
            Self::ShortHair => 35.0f32,
            Self::Skirt => 70.0,
            Self::Tail => 45.0,
            Self::Ears => 40.0,
            Self::Flesh => 12.0,
        };
        Some(SwingLimit::cone(widest.to_radians()))
    }
}
