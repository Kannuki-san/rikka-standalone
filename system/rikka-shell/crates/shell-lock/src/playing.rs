use rikka_mpris::Control;
use rikka_ui::{
    Align, Element, ImageSource, Inset, Length, MaterialSymbol, Space, Styled, TextStyled, View,
    motion, text,
};
use rikka_widgets::{ControlSize, button, column, icon, row};
use shell_feeds::{BLANK_SYMBOL, Cover, symbols};

use crate::glance::{Glance, Song};
use crate::look::{self, INK, disc};

const PILL: &str = "lock.playing";

pub(crate) const HEIGHT: f32 = 64.0;
const WIDTH: f32 = 360.0;
const COVER: f32 = 48.0;
const TITLE: f32 = 16.0;
const ARTIST: f32 = 13.0;
const SKIP: f32 = 22.0;
const PLAY: f32 = 28.0;

pub(crate) fn pill(glance: &Glance) -> Option<Element> {
    glance.song().map(|song| motion::mark(PILL, card(song)))
}

fn card(song: &Song) -> Element {
    let inset = (HEIGHT - COVER) / 2.0;
    look::pill(
        row! {
            cover(&song.cover);
            column! {
                motion::swap(
                    ("title", &song.title),
                    text(song.title.as_str())
                        .text_size(TITLE)
                        .semibold()
                        .color(INK)
                        .no_wrap(),
                );
                if let Some(artist) = &song.artist {
                    motion::swap(
                        ("artist", artist),
                        text(artist.as_str())
                            .text_size(ARTIST)
                            .color(INK)
                            .no_wrap(),
                    );
                }
            }
            .gap(Space::HAIR)
            .grow(1.0)
            .min_width(0.0);
            controls(song);
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center)
        .fill(),
        HEIGHT,
    )
    .padding(Inset::exact(0.0, Space::ROOMY.px(), 0.0, inset))
    .width(Length::px(WIDTH))
    .build()
}

fn cover(cover: &Cover) -> Element {
    let picture = match cover {
        Cover::Picture(source) => Some(source),
        Cover::Blank => None,
    };
    let blank = icon(MaterialSymbol::MUSIC_NOTE)
        .extent(Length::px(COVER * BLANK_SYMBOL))
        .color(INK);
    motion::swap(picture.map(ImageSource::key), disc(picture, blank, COVER))
}

fn controls(song: &Song) -> Element {
    let abilities = song.abilities;
    let (toggle, symbol) = symbols::toggle(song.playing);
    row! {
        press(MaterialSymbol::SKIP_PREVIOUS, SKIP, abilities.previous, Control::Previous);
        press(symbol, PLAY, abilities.toggle(), toggle);
        press(MaterialSymbol::SKIP_NEXT, SKIP, abilities.next, Control::Next);
    }
    .gap(Space::HAIR)
    .align_items(Align::Center)
    .build()
}

fn press(symbol: MaterialSymbol, size: f32, enabled: bool, control: Control) -> impl View {
    button(icon(symbol).extent(Length::px(size)).filled())
        .icon_only()
        .ghost()
        .focusless()
        .control_size(ControlSize::Medium)
        .ink(INK)
        .enabled(enabled)
        .on_press(move |glance: &mut Glance| glance.control(control.clone()))
}
