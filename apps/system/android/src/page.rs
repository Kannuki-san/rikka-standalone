use rikka_app::prelude::*;
use rikka_ui::Element;
use rikka_widgets::{column, row};

const EMBLEM: f32 = 44.0;

pub(crate) fn emblem(symbol: MaterialSymbol, tint: Color) -> Option<Element> {
    let emblem = icon(symbol)
        .filled()
        .extent(Length::px(EMBLEM))
        .color(tint);
    Some(emblem.any())
}

pub(crate) fn page(
    emblem: Option<Element>,
    heading: impl Into<Label>,
    body: impl View,
    buttons: impl View,
) -> Element {
    column! {
        emblem;
        text(heading).title().bold().fill_width();
        container(body).grow(1.0).fill_width();
        buttons;
    }
    .gap(Space::NORMAL)
    .align_items(Align::Start)
    .fill()
    .any()
}

/// The buttons at the bottom, where the last one is what the page is about.
pub(crate) fn choices<S: 'static>(
    cancel: impl Into<Label>,
    on_cancel: fn(&mut S),
    action: Option<Element>,
) -> Element {
    row! {
        spacer().grow(1.0);
        button(text(cancel)).ghost().on_press(on_cancel);
        action;
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

pub(crate) fn action<S: 'static>(
    symbol: MaterialSymbol,
    label: impl Into<Label>,
    on_press: fn(&mut S),
) -> Option<Element> {
    let button = button(labelled(symbol, label)).primary().on_press(on_press);
    Some(button.any())
}
