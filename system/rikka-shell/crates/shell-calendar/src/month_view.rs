use jiff::civil::Date;
use rikka_ui::{
    Align, Handler, IntoHandler, Length, MaterialSymbol, Space, Styled, TextRole, TextStyled, View,
    palette, text,
};
use rikka_widgets::{
    ControlSize, Stepping, button, column, column_of, icon, page_stack, row, spacer, stepping,
};
use shell_feeds::dates;

use crate::day::{Sheet, initials};
use crate::month;
use crate::week::Week;

const TURN: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    By(i32),
    Home,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Regular,
    Compact,
}

impl Density {
    fn diameter(self) -> f32 {
        match self {
            Density::Regular => 32.0,
            Density::Compact => 24.0,
        }
    }

    fn day(self) -> TextRole {
        match self {
            Density::Regular => TextRole::Label,
            Density::Compact => TextRole::Caption,
        }
    }

    fn title(self) -> TextRole {
        match self {
            Density::Regular => TextRole::Subheading,
            Density::Compact => TextRole::Label,
        }
    }
}

pub fn month_view<Marker>(
    today: Date,
    page: i32,
    week: Week,
    density: Density,
    on_turn: impl IntoHandler<(Turn,), (), Marker>,
) -> Stepping {
    let on_turn = on_turn.into_handler();
    let shown = month::paged(today, page);
    let sheet = Sheet { today, shown, week };
    let title = text(dates::month_of_year(shown))
        .role(density.title())
        .semibold()
        .no_wrap();
    let title = match page != 0 {
        true => title.color(palette().accent),
        false => title,
    };
    let index = month::index(shown);
    let rows = sheet.rows(density.diameter(), density.day());
    stepping(
        column! {
            row! {
                arrow(MaterialSymbol::CHEVRON_LEFT, -1, &on_turn);
                spacer().grow(1.0);
                button(page_stack(index, title))
                    .ghost()
                    .control_size(ControlSize::Small)
                    .on_press(on_turn.clone().map(|()| (Turn::Home,)));
                spacer().grow(1.0);
                arrow(MaterialSymbol::CHEVRON_RIGHT, 1, &on_turn);
            }
            .gap(Space::HAIR)
            .align_items(Align::Center)
            .fill_width();
            initials(week).fill_width();
            page_stack(index, column_of(rows).grow(1.0).fill_width())
                .grow(1.0)
                .fill_width();
        }
        .gap(Space::TIGHT)
        .grow(1.0),
    )
    .on_step(on_turn.map(|(by,): (i32,)| (Turn::By(by),)))
}

fn arrow(symbol: MaterialSymbol, by: i32, on_turn: &Handler<(Turn,)>) -> impl View + use<> {
    button(icon(symbol).extent(Length::px(TURN)))
        .icon_only()
        .ghost()
        .control_size(ControlSize::Small)
        .on_press(on_turn.clone().map(move |()| (Turn::By(by),)))
}
