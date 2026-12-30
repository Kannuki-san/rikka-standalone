#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Edits {
    #[default]
    Saved,
    Unsaved,
    Saving,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Occupancy {
    pub(crate) answering: bool,
    pub(crate) moving_files: bool,
    pub(crate) edits: Edits,
}

impl Occupancy {
    pub(crate) fn is_idle(self) -> bool {
        self == Occupancy::default()
    }
}
