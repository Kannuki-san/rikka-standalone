use rikka_app::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Pane {
    #[default]
    Apps,
    Options,
    Advanced,
}

impl Pane {
    pub(super) const ALL: [Self; 3] = [Self::Apps, Self::Options, Self::Advanced];

    pub(super) fn title(self) -> Label {
        match self {
            Self::Apps => tr!("settings.windows-apps.pane.apps"),
            Self::Options => tr!("settings.windows-apps.pane.options"),
            Self::Advanced => tr!("settings.windows-apps.pane.advanced"),
        }
    }

    pub(super) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub(super) fn index(self) -> usize {
        self as usize
    }
}
