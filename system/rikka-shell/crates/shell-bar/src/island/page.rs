use rikka_ui::{Label, MaterialSymbol, tr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Media,
    Today,
}

impl Page {
    pub(crate) const ALL: [Page; 2] = [Page::Media, Page::Today];

    #[must_use]
    pub(crate) fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub(crate) fn towards(step: i32) -> Page {
        match step > 0 {
            true => Page::Today,
            false => Page::Media,
        }
    }

    #[must_use]
    pub(crate) fn name(self) -> Label {
        match self {
            Page::Media => tr!("shell.island.page.media"),
            Page::Today => tr!("shell.island.page.today"),
        }
    }

    #[must_use]
    pub(crate) fn symbol(self) -> MaterialSymbol {
        match self {
            Page::Media => MaterialSymbol::MUSIC_NOTE,
            Page::Today => MaterialSymbol::CALENDAR_MONTH,
        }
    }
}
