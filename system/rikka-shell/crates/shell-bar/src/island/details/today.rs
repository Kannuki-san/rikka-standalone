use rikka_ui::{
    Align, Counting, Element, Justify, Length, Space, Styled, TextAlign, TextStyled, View, motion,
    text,
};
use rikka_weather::{ATTRIBUTION, TemperatureUnit};
use rikka_widgets::{Stepping, column, row, rule_upright};
use shell_calendar::{Density, Week, month_view};
use shell_feeds::{degrees, high_low, sky};

use crate::hourly::hourly;
use crate::island::forecast::Forecast;
use crate::island::state::Island;

const WEATHER: &str = "today.weather";

const SIDE: f32 = 228.0;
const MONTH: f32 = 208.0;
const HOURS: usize = 5;
const TIME: f32 = 40.0;
const SKY: f32 = 28.0;
const TEMPERATURE: f32 = 24.0;
const LINE: f32 = 2.0;

#[must_use]
pub(crate) fn view(island: &Island) -> Element {
    match island.dock().is_vertical() {
        true => stacked(island).build(),
        false => beside(island).build(),
    }
}

fn beside(island: &Island) -> impl View {
    row! {
        column! {
            clock(island);
            weather(island);
        }
        .gap(Space::NORMAL)
        .justify(Justify::Center)
        .width(Length::px(SIDE));
        rule_upright();
        month(island).grow(1.0).min_width(0.0);
    }
    .gap(Space::ROOMY)
    .align_items(Align::Stretch)
    .fill_width()
}

fn stacked(island: &Island) -> impl View {
    column! {
        clock(island);
        weather(island);
        month(island).fill_width();
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn clock(island: &Island) -> impl View {
    let clock = island.clock();
    let date = clock.long_date();
    column! {
        text(clock.time())
            .text_size(TIME)
            .light()
            .line_height(TIME)
            .no_wrap()
            .odometer(Counting::Up);
        motion::swap(date.clone(), text(date).muted().no_wrap());
    }
    .gap(LINE)
    .fill_width()
}

fn month(island: &Island) -> Stepping {
    month_view(
        island.today(),
        island.month(),
        Week::local(),
        Density::Compact,
        Island::turn_month,
    )
    .height(Length::px(MONTH))
}

fn weather(island: &Island) -> Option<Element> {
    let forecast = island.forecast()?;
    let unit = island.unit();
    let weather = column! {
        now(forecast, unit);
        hourly(forecast.report(), unit, HOURS);
        text(ATTRIBUTION)
            .caption()
            .faint()
            .align(TextAlign::End)
            .no_wrap()
            .fill_width();
    }
    .gap(Space::SNUG)
    .fill_width();
    Some(motion::unfold(WEATHER, weather))
}

fn now(forecast: &Forecast, unit: TemperatureUnit) -> impl View {
    let symbol = forecast.symbol();
    let condition = forecast.describe();
    row! {
        motion::swap(symbol, sky(symbol, SKY));
        text(degrees(forecast.now(), unit))
            .text_size(TEMPERATURE)
            .no_wrap()
            .odometer(Counting::Value(f64::from(forecast.now().in_unit(unit))));
        column! {
            if let Some(place) = forecast.place() {
                motion::swap(place.to_owned(), text(place).caption().faint().no_wrap());
            }
            motion::swap(condition.clone(), text(condition).caption().muted().no_wrap());
            forecast.today().map(|today| {
                let range = high_low(today, unit);
                motion::roll(range.to_string(), text(range).caption().muted().no_wrap())
            });
        }
        .gap(LINE)
        .align_items(Align::End)
        .grow(1.0)
        .min_width(0.0);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}
