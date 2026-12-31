use rikka_settings::session::appearance::TaskbarPosition;
use rikka_types::Point;
use rikka_ui::{Element, Length, Space, Styled, View, motion};
use rikka_widgets::{ControlSize, column_of, container, page_stack, segmented, stepping};

use crate::island::cover_transition::CoverTarget;
use crate::island::details::{media, rows, today};
use crate::island::live::Live;
use crate::island::page::Page;
use crate::island::state::Island;

const ROWS: usize = 3;
const SWITCHER: f32 = 36.0;
const GAP: Space = Space::SNUG;

const NARROW: f32 = 360.0;
const WIDE: f32 = 560.0;

const PAGES: &str = "island.pages";
const TURNING: &str = "island.turning";

#[must_use]
pub(crate) fn width(island: &Island) -> f32 {
    match (island.page(), island.dock().is_vertical()) {
        (Page::Today, false) => WIDE,
        (Page::Today, true) | (Page::Media, _) => NARROW,
    }
}

pub(crate) fn view(island: &Island, live_activities: &[Live]) -> (Element, Option<CoverTarget>) {
    let page = island.page();
    let switcher = island
        .player()
        .map(|_| motion::unfold(TURNING, switcher(page)));
    let switcher_last = island.dock().edge().position() == TaskbarPosition::Bottom;
    let above = match &switcher {
        Some(_) if !switcher_last => SWITCHER + GAP.px(),
        _ => 0.0,
    };
    let (content, cover_target) = match island.player().filter(|_| page == Page::Media) {
        Some(player) => (
            media::card(player, island).build(),
            Some(media::cover_target(player).inset(Point::new(0.0, above))),
        ),
        None => (today::view(island), None),
    };
    let pages = page_stack(page.index(), content)
        .fill_width()
        .build()
        .keyed(PAGES);
    let rows = live_activities
        .iter()
        .filter(|live| !matches!(live, Live::Media(_)))
        .take(ROWS)
        .map(|live| rows::row(live, island));
    let mut children: Vec<Element> = std::iter::once(pages).chain(rows).collect();
    if let Some(switcher) = switcher {
        let at = if switcher_last { children.len() } else { 0 };
        children.insert(at, switcher);
    }
    let card = stepping(column_of(children).gap(GAP).fill_width())
        .on_step(|island: &mut Island, by: i32| island.turn_to(Page::towards(by)))
        .fill_width()
        .build();
    (card, cover_target)
}

fn switcher(page: Page) -> impl View {
    container(
        segmented(page.index())
            .segments(Page::ALL.map(Page::name))
            .glyphs(Page::ALL.map(Page::symbol))
            .control_size(ControlSize::Small)
            .focusless()
            .on_select(|island: &mut Island, index: usize| island.turn_to(Page::ALL[index])),
    )
    .center()
    .height(Length::px(SWITCHER))
    .fill_width()
}
