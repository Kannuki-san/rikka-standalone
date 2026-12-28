use rikka_format::percent;
use rikka_ui::{Align, Counting, Element, Length, MaterialSymbol, Space, View, motion};
use rikka_weather::{ATTRIBUTION, Now, TemperatureUnit};
use rikka_widgets::{icon, row};
use shell_feeds::{degrees, symbol};

use crate::glance::{Battery, Glance};
use crate::look::{INK, display};

const WEATHER: &str = "lock.weather";
const BATTERY: &str = "lock.battery";

const SIZE: f32 = 26.0;
const GLYPH: f32 = 28.0;

pub(crate) fn line(day: String, glance: &Glance) -> Element {
    row! {
        motion::roll(day.clone(), display(day, SIZE));
        if let Some(now) = glance.weather() {
            motion::advance(WEATHER, weather(now, glance.unit()));
        }
        if let Some(now) = glance.battery() {
            motion::advance(BATTERY, battery(now));
        }
    }
    .gap(Space::LOOSE)
    .align_items(Align::Center)
    .build()
}

fn weather(now: &Now, unit: TemperatureUnit) -> Element {
    beside(
        symbol(now.condition, now.daytime),
        display(degrees(now.temperature, unit), SIZE)
            .odometer(Counting::Value(f64::from(now.temperature.in_unit(unit)))),
    )
    .tooltip(ATTRIBUTION)
}

fn battery(now: Battery) -> Element {
    beside(
        now.symbol,
        display(percent(now.charge), SIZE).odometer(Counting::Value(f64::from(now.charge))),
    )
}

fn beside(glyph: MaterialSymbol, reading: impl View) -> Element {
    row! {
        icon(glyph).extent(Length::px(GLYPH)).filled().color(INK);
        reading;
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .build()
}
