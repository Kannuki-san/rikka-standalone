mod ipc;
mod layout;
mod physics;
mod text;
mod ui;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Page {
    pub(crate) suite: &'static str,
    pub(crate) title: &'static str,
    pub(crate) about: &'static str,
    pub(crate) charts: &'static [Chart],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Chart {
    pub(crate) key: &'static str,
    pub(crate) title: &'static str,
    pub(crate) about: &'static str,
    pub(crate) groups: &'static [Group],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Group {
    pub(crate) case: &'static str,
    pub(crate) label: &'static str,
}

pub(crate) const PAGES: [Page; 10] = [
    ui::APPS,
    ui::FRAMES,
    layout::LAYOUT,
    text::SHAPING,
    text::PARAGRAPHS,
    text::RASTER,
    text::FONTS,
    text::UNICODE,
    physics::PHYSICS,
    ipc::IPC,
];

const fn group(case: &'static str, label: &'static str) -> Group {
    Group { case, label }
}

pub fn suites() -> impl Iterator<Item = &'static str> {
    PAGES.iter().map(|page| page.suite)
}
