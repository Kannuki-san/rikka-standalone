use std::sync::Arc;

use ade_video_workshop::{Shown, Work};
use rikka_app::prelude::*;
use rikka_format::display_file_name;
use rikka_ui::Action;
use rikka_video_playback::Readout;
use rikka_widgets::{column, live_observed, row};

use crate::chrome::{self, Doing, GLYPH, INSET, chip};
use crate::video::stage::Stage;
use crate::video::strip::Strip;
use crate::video::watching::{Rendering, Watching};

pub(crate) fn view(watching: &Watching) -> impl View {
    let body = match (&watching.on_show, &watching.refused) {
        (Some(shown), _) => motion::swap(("video", &shown.file), program(watching, shown)),
        (None, Some(reason)) => motion::swap(
            "failed",
            status_page(MaterialSymbol::ERROR, Label::from(reason.as_str())).fill(),
        ),
        (None, None) => motion::swap(
            "empty",
            status_page(MaterialSymbol::MOVIE, tr!("video.empty")).fill(),
        ),
    };
    container(body).fill()
}

fn program(watching: &Watching, shown: &Shown) -> impl View {
    let stage = Stage {
        project: Arc::clone(&shown.project),
        preview: watching.playback.preview().clone(),
        transport: watching.transport.clone(),
        rendering: watching
            .rendering
            .as_ref()
            .map(|rendering| rendering.picture.clone()),
        on_point: Action::new(Watching::point),
    };
    let trouble = watching.refused.as_deref().map(Label::from);
    let unwritten = shown
        .unwritten
        .as_deref()
        .map(|reason| tr!("studio.unwritten", reason = reason));
    let mut told: Vec<Element> = Vec::new();
    told.extend(trouble.into_iter().chain(unwritten).map(chrome::trouble));
    told.extend(watching.pointed.as_deref().map(chrome::pointed));
    told.extend(
        watching
            .doing
            .as_ref()
            .map(|doing| caption(doing, watching.rendering.as_ref())),
    );
    let seen = column_of(vec![
        container(Element::new(stage).fill())
            .background(palette().surface_variant)
            .fill()
            .any(),
        title(shown).pinned(Pin::TopStart, INSET, INSET).any(),
        chrome::told(told),
    ])
    .fill();
    column_of(vec![seen.any(), foot(watching, shown)]).fill()
}

fn title(shown: &Shown) -> Container {
    let format = shown.project.format();
    chip(
        column! {
            text(Label::from(shown.name.as_str())).label().no_wrap();
            text(tr!("picture.size", width = format.width, height = format.height))
                .caption()
                .muted()
                .no_wrap();
        }
        .gap(Space::TIGHT),
    )
}

fn foot(watching: &Watching, shown: &Shown) -> Element {
    let strip = Strip {
        project: Arc::clone(&shown.project),
        transport: watching.transport.clone(),
        lit: Arc::clone(&watching.lit),
        on_seek: Action::new(Watching::seek),
    };
    let height = strip.height();
    let transport = watching.transport.clone();
    let play = live_observed(move || {
        let (symbol, told) = match transport.is_playing() {
            true => (MaterialSymbol::PAUSE, tr!("video.pause")),
            false => (MaterialSymbol::PLAY_ARROW, tr!("video.play")),
        };
        button(icon(symbol).extent(Length::px(GLYPH)))
            .secondary()
            .small()
            .icon_only()
            .on_press(Watching::toggle)
            .tooltip(told)
    });
    let time = Readout::new(watching.transport.clone(), shown.project.end());
    container(
        row! {
            play;
            Element::new(strip).height(height).grow(1.0);
            time;
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
    .fill_width()
    .background(palette().surface)
    .padding(Inset::xy(12.0, 8.0))
    .any()
}

fn wording(work: &Work) -> (MaterialSymbol, Label) {
    match work {
        Work::Reading => (MaterialSymbol::LIST, tr!("video.doing.reading")),
        Work::Studying(path) => (
            MaterialSymbol::VISIBILITY,
            tr!(
                "video.doing.studying",
                name = display_file_name(path).as_str()
            ),
        ),
        Work::Listening => (MaterialSymbol::GRAPHIC_EQ, tr!("video.doing.listening")),
        Work::Looking => (MaterialSymbol::VISIBILITY, tr!("video.doing.looking")),
        Work::Editing(name) => (MaterialSymbol::EDIT, Label::from(name.as_str())),
        Work::Showing => (MaterialSymbol::PLAY_ARROW, tr!("video.doing.showing")),
        Work::Travelling => (MaterialSymbol::HISTORY, tr!("video.doing.travelling")),
        Work::Beginning(name) => (
            MaterialSymbol::MOVIE,
            tr!("video.doing.beginning", name = name.as_str()),
        ),
        Work::Opening(path) => (
            MaterialSymbol::FOLDER_OPEN,
            tr!(
                "video.doing.opening",
                name = display_file_name(path).as_str()
            ),
        ),
        Work::Saving(path) => (
            MaterialSymbol::SAVE,
            tr!(
                "video.doing.saving",
                name = display_file_name(path).as_str()
            ),
        ),
        Work::Exporting => (MaterialSymbol::FILE_EXPORT, tr!("video.doing.exporting")),
    }
}

fn caption(doing: &Doing<Work>, rendering: Option<&Rendering>) -> Element {
    let (symbol, label) = match (&doing.work, rendering) {
        (Work::Exporting, Some(rendering)) => (
            MaterialSymbol::FILE_EXPORT,
            tr!(
                "video.doing.rendering",
                percent = (rendering.share * 100.0).floor() as u32
            ),
        ),
        (work, _) => wording(work),
    };
    chrome::caption(symbol, label, doing.progress)
}
