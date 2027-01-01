use desk_layout::{Calendar, FirstDay, Size, WidgetId};
use jiff::civil::{Date, Weekday};
use rikka_ui::{
    Align, Element, Justify, Length, Space, Styled, TextAlign, TextRole, TextStyled, View, motion,
    text,
};
use rikka_widgets::{column, column_of, row, row_of, rule_upright, spacer};
use shell_calendar::{Density, Sheet, Turn, Week, initials, month, month_view};
use shell_feeds::{NameLength, dates, weekday};

use crate::widgets::card::padded;
use crate::widgets::kit::{Eyebrow, LINE, display, eyebrow, rolled};
use crate::widgets::live::Live;
use crate::widgets::sources::Sources;

const SMALL_DAY: f32 = 44.0;
const STRIP_DAY: f32 = 18.0;
const MEDIUM_DAY: f32 = 48.0;
const MEDIUM_SIDE: f32 = 92.0;
const MEDIUM_CELL: f32 = 18.0;
const INITIAL: f32 = 10.0;

#[must_use]
pub(crate) fn view(id: WidgetId, calendar: &Calendar, size: Size, sources: &Sources) -> Element {
    let today = sources.feeds.wall.today();
    let week = week(calendar.first_day);
    match size {
        Size::Small => small(today, week),
        Size::Medium => medium(today, week),
        Size::Large | Size::ExtraLarge => large(id, today, week, sources.page(id)),
    }
}

fn week(first_day: FirstDay) -> Week {
    let week = Week::local();
    match first_day {
        FirstDay::Locale => week,
        FirstDay::Sunday => week.starting(Weekday::Sunday),
        FirstDay::Monday => week.starting(Weekday::Monday),
        FirstDay::Saturday => week.starting(Weekday::Saturday),
    }
}

fn weekday_of(today: Date) -> Eyebrow {
    eyebrow(weekday(today.weekday(), NameLength::Long))
        .accent()
        .centered()
}

fn small(today: Date, week: Week) -> Element {
    let sheet = Sheet {
        today,
        shown: today,
        week,
    };
    let strip = month::week(today, week.first()).map(|date| {
        column! {
            text(dates::initial(date.weekday()))
                .text_size(INITIAL)
                .semibold()
                .faint()
                .align(TextAlign::Center)
                .no_wrap();
            sheet.mark(date, STRIP_DAY, TextRole::Caption);
        }
        .gap(LINE)
        .align_items(Align::Center)
        .grow(1.0)
        .min_width(0.0)
        .build()
    });
    padded(
        column! {
            weekday_of(today);
            motion::roll(today.day(), display(today.day().to_string(), SMALL_DAY));
            rolled(dates::month_of_year(today), |month| month.caption().muted().no_wrap());
            spacer().grow(1.0);
            row_of(strip).fill_width();
        }
        .gap(LINE)
        .align_items(Align::Center)
        .fill(),
    )
}

fn medium(today: Date, week: Week) -> Element {
    let sheet = Sheet {
        today,
        shown: today,
        week,
    };
    let rows = sheet.rows(MEDIUM_CELL, TextRole::Caption);
    padded(
        row! {
            column! {
                weekday_of(today);
                motion::roll(today.day(), display(today.day().to_string(), MEDIUM_DAY));
                rolled(dates::month(today), |month| month.label().muted().no_wrap());
            }
            .gap(LINE)
            .align_items(Align::Center)
            .justify(Justify::Center)
            .width(Length::px(MEDIUM_SIDE))
            .fill_height();
            rule_upright();
            column_of(std::iter::once(initials(week).fill_width().build()).chain(rows))
                .grow(1.0)
                .min_width(0.0)
                .fill_height();
        }
        .gap(Space::NORMAL)
        .fill(),
    )
}

fn large(id: WidgetId, today: Date, week: Week, page: i32) -> Element {
    let on_turn = move |live: &mut Live, turn: Turn| match turn {
        Turn::By(by) => live.turn_page(id, by),
        Turn::Home => live.back_to_today(id),
    };
    padded(month_view(today, page, week, Density::Regular, on_turn).fill())
}
