use rikka_ui::{Label, MaterialSymbol, tr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Media,
    Today,
    Stash,
}

impl Page {
    #[must_use]
    pub(crate) fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub(crate) fn name(self) -> Label {
        match self {
            Page::Media => tr!("shell.island.page.media"),
            Page::Today => tr!("shell.island.page.today"),
            Page::Stash => tr!("shell.island.page.stash"),
        }
    }

    #[must_use]
    pub(crate) fn symbol(self) -> MaterialSymbol {
        match self {
            Page::Media => MaterialSymbol::MUSIC_NOTE,
            Page::Today => MaterialSymbol::CALENDAR_MONTH,
            Page::Stash => MaterialSymbol::INVENTORY_2,
        }
    }
}
