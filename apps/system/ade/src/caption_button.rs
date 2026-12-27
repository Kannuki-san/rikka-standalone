use rikka_app::prelude::*;

const GLYPH: f32 = 17.0;

pub(crate) fn caption_button<Marker>(
    symbol: MaterialSymbol,
    tooltip: impl Into<Tooltip>,
    press: impl IntoHandler<(), (), Marker>,
) -> Element {
    button(icon(symbol).extent(Length::px(GLYPH)))
        .icon_only()
        .ghost()
        .small()
        .on_press(press)
        .tooltip(tooltip)
}
