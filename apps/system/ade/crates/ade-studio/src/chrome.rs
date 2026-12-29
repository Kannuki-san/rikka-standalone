use rikka_app::prelude::*;
use rikka_widgets::row;

pub(crate) const SIZE: (f32, f32) = (1120.0, 680.0);
pub(crate) const SMALLEST: (f32, f32) = (480.0, 270.0);
pub(crate) const INSET: f32 = 14.0;
pub(crate) const GLYPH: f32 = 18.0;
const WIDEST: f32 = 560.0;
const SOLID: f32 = 0.92;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Progress {
    Busy,
    Done,
    Refused,
}

/// What the agent does right now, or did last.
#[derive(Clone, Debug)]
pub(crate) struct Doing<W> {
    pub(crate) work: W,
    pub(crate) progress: Progress,
}

impl<W> Doing<W> {
    pub(crate) fn begun(work: W) -> Doing<W> {
        Doing {
            work,
            progress: Progress::Busy,
        }
    }

    pub(crate) fn ended(&mut self, is_refused: bool) {
        self.progress = match is_refused {
            true => Progress::Refused,
            false => Progress::Done,
        };
    }
}

pub(crate) fn chip(content: impl View) -> Container {
    container(content)
        .background(palette().surface.with_alpha(SOLID))
        .radius(Corner::Panel)
        .padding(Inset::xy(12.0, 8.0))
}

pub(crate) fn trouble(reason: Label) -> Element {
    motion::unfold(
        ("trouble", reason.to_string()),
        chip(text(reason).caption().color(palette().danger)).max_width(WIDEST),
    )
}

pub(crate) fn pointed(place: &str) -> Element {
    motion::unfold(
        ("pointed", place),
        chip(
            row! {
                icon(MaterialSymbol::LOCATION_ON)
                    .extent(Length::px(GLYPH))
                    .color(palette().accent);
                text(tr!("studio.pointed", place = place)).caption().shrink(1.0);
            }
            .gap(Space::SNUG)
            .align_items(Align::Center),
        )
        .max_width(WIDEST),
    )
}

pub(crate) fn caption(symbol: MaterialSymbol, label: Label, progress: Progress) -> Element {
    let over = |color: Color| {
        let mark = icon(symbol).extent(Length::px(GLYPH)).color(color);
        motion::mark("over", mark)
    };
    let mark = match progress {
        Progress::Busy => motion::mark("busy", spinner().extent(Length::px(GLYPH))),
        Progress::Done => over(palette().accent),
        Progress::Refused => over(palette().danger),
    };
    chip(
        row! {
            mark;
            motion::roll(label.to_string(), text(label).label().shrink(1.0));
            if let Progress::Refused = progress {
                motion::advance(
                    "refused",
                    text(tr!("studio.refused")).caption().muted().no_wrap(),
                );
            }
        }
        .gap(Space::SNUG)
        .align_items(Align::Center),
    )
    .max_width(WIDEST)
    .any()
    .keyed("caption")
}

pub(crate) fn told(lines: Vec<Element>) -> Element {
    column_of(lines)
        .gap(Space::SNUG)
        .align_items(Align::Start)
        .pinned(Pin::BottomStart, INSET, INSET)
        .any()
}
