use rikka_types::Color;
use rikka_ui::{
    Element, Family, ImageSource, Label, Length, Styled, Text, TextStyled, View, font, text,
};
use rikka_widgets::{Container, ImageFit, container, image};

pub(crate) const INK: Color = Color::WHITE;
pub(crate) const CLOCK: Color = Color::rgba(1.0, 1.0, 1.0, 0.8);

const FILL: Color = Color::rgba(1.0, 1.0, 1.0, 0.24);

pub(crate) fn display(words: impl Into<Label>, size: f32) -> Text {
    text(words)
        .family(Family::parse(font::INTER_DISPLAY))
        .text_size(size)
        .semibold()
        .color(INK)
        .no_wrap()
}

pub(crate) fn pill(child: impl View, height: f32) -> Container {
    container(child)
        .background(FILL)
        .radius(height / 2.0)
        .height(Length::px(height))
}

pub(crate) fn disc(picture: Option<&ImageSource>, stand_in: impl View, side: f32) -> Element {
    match picture {
        Some(source) => image(source.clone())
            .fit(ImageFit::Cover)
            .radius(side / 2.0)
            .width(Length::px(side))
            .height(Length::px(side))
            .build(),
        None => pill(stand_in, side)
            .center()
            .width(Length::px(side))
            .build(),
    }
}
