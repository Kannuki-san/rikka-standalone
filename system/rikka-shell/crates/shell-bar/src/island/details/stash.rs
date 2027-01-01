use std::path::Path;
use std::sync::Arc;

use rikka_file_icon::file_symbol;
use rikka_mime::Family;
use rikka_theme::{Corner, Hue, Palette, Theme};
use rikka_types::{Color, Point};
use rikka_ui::{
    Align, Counting, DragActions, DragEnd, DragStart, Element, Inset, Length, MaterialSymbol,
    Offer, Space, Styled, TextStyled, View, hash_of, motion, palette, text, theme, tr,
};
use rikka_widgets::{
    ControlSize, DragArt, ImageFit, button, column, container, drag_source, drag_stack, icon,
    image, lazy_column, row, spacer, spinner,
};
use shell_stash::Item;

use crate::island::details::highlight::highlight;
use crate::island::state::{Arrival, Island};

const ART: f32 = 36.0;
const GLYPH: f32 = 22.0;
const GAP: Space = Space::HAIR;
const ROW: f32 = 44.0;
const LIST: f32 = 4.0 * (ROW + GAP.px());
const EMPTY: f32 = 96.0;
const SYMBOL: f32 = 32.0;
const SMALL: f32 = 18.0;
const RIM: f32 = 1.5;
const TINT: f32 = 0.35;

const HEADER: &str = "stash.header";
const LISTED: &str = "stash.list";
const STATUS: &str = "stash.status";

#[must_use]
pub(crate) fn view(island: &Island) -> Element {
    let held = island.held();
    let palette = palette();
    let (fill, rim) = match island.arrival() {
        Some(Arrival::Hovering) => (palette.selection.scale_alpha(TINT), palette.accent),
        _ => (Color::TRANSPARENT, Color::TRANSPARENT),
    };
    let content = match held.is_empty() {
        true => motion::swap((STATUS, island.arrival()), status(island.arrival())),
        false => motion::swap(LISTED, listed(held, island.arrival())),
    };
    container(content)
        .padding(Space::TIGHT)
        .background(fill)
        .border(RIM, rim)
        .radius(Corner::Control)
        .fill_width()
        .build()
}

fn status(arrival: Option<Arrival>) -> Element {
    let palette = palette();
    let mark = |symbol: MaterialSymbol, color: Color| {
        icon(symbol).extent(Length::px(SYMBOL)).color(color).build()
    };
    let shown = match arrival {
        Some(Arrival::Hovering) => mark(MaterialSymbol::INVENTORY_2, palette.accent),
        Some(Arrival::Filing) => spinner().extent(Length::px(SYMBOL)).build(),
        Some(Arrival::Refused) => refusal(),
        None => mark(MaterialSymbol::INVENTORY_2, palette.text_muted),
    };
    container(shown)
        .center()
        .height(Length::px(EMPTY))
        .fill_width()
        .build()
}

fn refusal() -> Element {
    let palette = palette();
    row! {
        icon(MaterialSymbol::ERROR).extent(Length::px(SMALL)).filled().color(palette.danger);
        text(tr!("shell.island.stash.refused")).label().no_wrap();
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .build()
}

fn listed(held: &Arc<[Item]>, arrival: Option<Arrival>) -> Element {
    let (shown, named) = (Arc::clone(held), Arc::clone(held));
    let height = held.len() as f32 * (ROW + GAP.px());
    column! {
        if held.len() > 1 {
            motion::unfold(HEADER, header(held));
        }
        if arrival == Some(Arrival::Refused) {
            motion::unfold(STATUS, refusal());
        }
        lazy_column(held.len(), move |slot| entry(&shown[slot.index]))
            .uniform(ROW)
            .gap(GAP)
            .named(move |index| hash_of(named[index].path()))
            .height(Length::px(height.min(LIST)))
            .fill_width();
    }
    .gap(Space::TIGHT)
    .fill_width()
    .build()
}

fn header(held: &Arc<[Item]>) -> impl View {
    let count = held.len();
    let grip = highlight(
        row! {
            icon(MaterialSymbol::DRAG_INDICATOR)
                .extent(Length::px(SMALL))
                .color(palette().text_muted);
            text(tr!("shell.island.stash.count", count = count))
                .label()
                .medium()
                .no_wrap()
                .odometer(Counting::Value(count as f64));
        }
        .gap(Space::TIGHT)
        .align_items(Align::Center)
        .padding(Inset::xy(Space::TIGHT.px(), Space::TIGHT.px())),
    );
    row! {
        drag_source(grip, lift(Arc::clone(held)));
        spacer().grow(1.0);
        button(text(tr!("shell.island.stash.clear")))
            .ghost()
            .control_size(ControlSize::Small)
            .focusless()
            .on_press(Island::clear_stash);
    }
    .align_items(Align::Center)
    .fill_width()
}

fn entry(item: &Item) -> Element {
    let unwanted = Arc::clone(item.path());
    let uri = item.uri();
    let face = highlight(
        row! {
            art(item);
            text(item.name()).label().no_wrap().grow(1.0).min_width(0.0);
            button(icon(MaterialSymbol::CLOSE).extent(Length::px(SMALL)))
                .icon_only()
                .ghost()
                .control_size(ControlSize::Small)
                .focusless()
                .on_press(move |island: &mut Island| island.discard(Arc::clone(&unwanted)));
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .padding(Inset::xy(Space::TIGHT.px(), Space::TIGHT.px()))
        .fill_width(),
    );
    drag_source(face, lift(Arc::from([item.clone()])))
        .on_press(move |island: &mut Island| island.open_held(uri.clone()))
        .fill_width()
        .build()
}

fn art(item: &Item) -> Element {
    if let Some(preview) = item.preview() {
        let pixels = preview.pixels();
        return image(preview.source())
            .natural_size(pixels.width, pixels.height)
            .fit(ImageFit::Cover)
            .radius(Corner::Item)
            .size(Length::px(ART), Length::px(ART))
            .build();
    }
    let palette = palette();
    container(
        icon(file_symbol(item.family()))
            .extent(Length::px(GLYPH))
            .filled()
            .color(tint(item.family(), &theme(), &palette)),
    )
    .center()
    .background(palette.surface_variant)
    .radius(Corner::Item)
    .size(Length::px(ART), Length::px(ART))
    .build()
}

fn tint(family: Family, theme: &Theme, palette: &Palette) -> Color {
    match family {
        Family::Folder => theme.bright_hue(Hue::Yellow),
        _ => palette.text_muted,
    }
}

fn lift(items: Arc<[Item]>) -> impl Fn(&Theme, Point) -> Option<DragStart> + 'static {
    move |theme, _| {
        let first = items.first()?;
        let art = match first.preview() {
            Some(preview) => DragArt::Picture {
                source: preview.source(),
                pixels: preview.pixels(),
            },
            None => DragArt::Glyph {
                symbol: file_symbol(first.family()),
                tint: tint(first.family(), theme, &theme.palette()),
            },
        };
        let uris: Vec<String> = items.iter().map(Item::uri).collect();
        let lines: Vec<_> = items
            .iter()
            .map(|item| item.path().to_string_lossy())
            .collect();
        let offer = Offer::uris(&uris).with_text(lines.join("\n"));
        let taken: Arc<[Arc<Path>]> = items.iter().map(|item| Arc::clone(item.path())).collect();
        Some(
            DragStart::new(offer, drag_stack(theme.clone(), art, items.len()))
                .actions(DragActions::COPY_OR_MOVE)
                .on_end(move |island: &mut Island, end: DragEnd| {
                    island.taken_out(Arc::clone(&taken), end);
                }),
        )
    }
}
