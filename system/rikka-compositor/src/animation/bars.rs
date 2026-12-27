#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Bars {
    Hidden,
    Still,
    Riding { shift: f64, presence: f32 },
}

impl Bars {
    pub(crate) fn drawn(self) -> bool {
        self != Self::Hidden
    }

    pub(crate) fn presence(self) -> f32 {
        match self {
            Self::Hidden => 0.0,
            Self::Still => 1.0,
            Self::Riding { presence, .. } => presence,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ride {
    Stay,
    Leave,
    Arrive,
    Away,
}

impl Ride {
    pub(super) fn between(hidden: bool, hides: bool) -> Self {
        match (hidden, hides) {
            (false, false) => Self::Stay,
            (false, true) => Self::Leave,
            (true, false) => Self::Arrive,
            (true, true) => Self::Away,
        }
    }

    pub(super) fn ends_hidden(self) -> bool {
        matches!(self, Self::Leave | Self::Away)
    }
}
