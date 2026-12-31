use rikka_ui::{Align, Space, Styled, TextAlign, TextStyled, View, motion, text};
use rikka_weather::{Report, TemperatureUnit};
use rikka_widgets::{Flex, column, row_of};
use shell_feeds::{coming_hours, degrees, sky, symbol};

const SKY: f32 = 20.0;

pub(crate) fn hourly(report: &Report, unit: TemperatureUnit, count: usize) -> Flex {
    row_of(coming_hours(report, count).map(|(when, hour)| {
        let temperature = degrees(hour.temperature, unit);
        column! {
            motion::roll(
                when.to_string(),
                text(when).caption().muted().align(TextAlign::Center).no_wrap().fill_width(),
            );
            sky(symbol(hour.condition, hour.daytime), SKY);
            motion::roll(
                temperature.clone(),
                text(temperature)
                    .caption()
                    .medium()
                    .align(TextAlign::Center)
                    .no_wrap()
                    .fill_width(),
            );
        }
        .gap(Space::HAIR)
        .align_items(Align::Center)
        .grow(1.0)
        .min_width(0.0)
        .build()
    }))
    .fill_width()
}
