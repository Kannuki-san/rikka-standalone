use ade_picture_workshop::Work;
use rikka_app::prelude::*;
use rikka_format::display_file_name;
use rikka_ui::Action;
use rikka_widgets::{column, row};

use crate::chrome::{self, Doing, GLYPH, INSET, chip};
use crate::picture::canvas::Canvas;
use crate::picture::watching::{OnShow, Watching};

pub(crate) fn view(watching: &Watching) -> impl View {
    let body = match (&watching.on_show, &watching.refused) {
        (Some(shown), _) => motion::swap(("picture", &shown.name), stage(watching, shown)),
        (None, Some(reason)) => motion::swap(
            "failed",
            status_page(MaterialSymbol::ERROR, Label::from(reason.as_str())).fill(),
        ),
        (None, None) => motion::swap(
            "empty",
            status_page(MaterialSymbol::IMAGE, tr!("picture.empty")).fill(),
        ),
    };
    container(body).fill()
}

fn stage(watching: &Watching, shown: &OnShow) -> impl View {
    let canvas = Canvas {
        camera: watching.camera.clone(),
        frames: shown.frames.clone(),
        before: watching.before.clone(),
        compares: watching.compares,
        lit: watching.lit,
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
    told.extend(watching.doing.as_ref().map(caption));
    column_of(vec![
        container(Element::new(canvas).fill())
            .background(palette().surface_variant)
            .fill()
            .any(),
        title(shown).pinned(Pin::TopStart, INSET, INSET).any(),
        tools(watching).pinned(Pin::TopEnd, INSET, INSET).any(),
        chrome::told(told),
    ])
    .fill()
}

fn title(shown: &OnShow) -> Container {
    let size = shown.frames.size;
    chip(
        column! {
            text(Label::from(&*shown.name)).label().no_wrap();
            text(tr!("picture.size", width = size.width as u32, height = size.height as u32))
                .caption()
                .muted()
                .no_wrap();
        }
        .gap(Space::TIGHT),
    )
}

fn tools(watching: &Watching) -> impl View + Styled {
    let tool = |symbol: MaterialSymbol| {
        button(icon(symbol).extent(Length::px(GLYPH)))
            .small()
            .icon_only()
    };
    row! {
        if watching.before.is_some() {
            motion::mark(
                ("before", watching.compares),
                match watching.compares {
                    true => tool(MaterialSymbol::COMPARE),
                    false => tool(MaterialSymbol::COMPARE).secondary(),
                }
                .on_press(Watching::compare)
                .tooltip(tr!("picture.before")),
            );
        }
        tool(MaterialSymbol::FIT_SCREEN)
            .secondary()
            .on_press(Watching::fit)
            .tooltip(tr!("studio.show_all"));
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
}

fn wording(work: &Work) -> (MaterialSymbol, Label) {
    match work {
        Work::Reading => (MaterialSymbol::LIST, tr!("picture.doing.reading")),
        Work::Looking => (MaterialSymbol::VISIBILITY, tr!("picture.doing.looking")),
        Work::Measuring => (MaterialSymbol::STRAIGHTEN, tr!("picture.doing.measuring")),
        Work::Editing(name) => (MaterialSymbol::EDIT, Label::from(name.as_str())),
        Work::Travelling => (MaterialSymbol::HISTORY, tr!("picture.doing.travelling")),
        Work::Beginning(name) => (
            MaterialSymbol::IMAGE,
            tr!("picture.doing.beginning", name = name.as_str()),
        ),
        Work::Opening(path) => (
            MaterialSymbol::FOLDER_OPEN,
            tr!(
                "picture.doing.opening",
                name = display_file_name(path).as_str()
            ),
        ),
        Work::Saving(path) => (
            MaterialSymbol::SAVE,
            tr!(
                "picture.doing.saving",
                name = display_file_name(path).as_str()
            ),
        ),
        Work::Closing => (MaterialSymbol::CHECK, tr!("picture.doing.closing")),
    }
}

fn caption(doing: &Doing<Work>) -> Element {
    let (symbol, label) = wording(&doing.work);
    chrome::caption(symbol, label, doing.progress)
}
