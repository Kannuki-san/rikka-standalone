use jiff::civil::Date;
use rikka_ui::{
    Align, Element, Length, Styled, TextAlign, TextRole, TextStyled, View, palette, text,
};
use rikka_widgets::{Container, Flex, container, row_of};
use shell_feeds::dates;

use crate::month;
use crate::week::Week;

#[derive(Clone, Copy, Debug)]
pub struct Sheet {
    pub today: Date,
    pub shown: Date,
    pub week: Week,
}

impl Sheet {
    pub fn mark(self, date: Date, diameter: f32, role: TextRole) -> Container {
        let label = text(date.day().to_string())
            .role(role)
            .align(TextAlign::Center)
            .no_wrap();
        let spot = Length::px(diameter);
        let marked = match date == self.today {
            true => container(label.semibold().color(palette().on_accent))
                .background(palette().accent)
                .radius(diameter / 2.0),
            false => {
                let elsewhere =
                    (date.year(), date.month()) != (self.shown.year(), self.shown.month());
                container(match (elsewhere, self.week.rests(date.weekday())) {
                    (true, _) => label.faint(),
                    (false, true) => label.muted(),
                    (false, false) => label,
                })
            }
        };
        marked.center().width(spot).height(spot)
    }

    pub fn rows(self, diameter: f32, role: TextRole) -> impl Iterator<Item = Element> {
        month::weeks(self.shown, self.week.first())
            .into_iter()
            .map(move |week| {
                row_of(week.map(|date| {
                    container(self.mark(date, diameter, role))
                        .center()
                        .grow(1.0)
                        .build()
                }))
                .align_items(Align::Center)
                .grow(1.0)
                .fill_width()
                .build()
            })
    }
}

pub fn initials(week: Week) -> Flex {
    row_of(week.days().into_iter().map(move |day| {
        let initial = text(dates::initial(day))
            .caption()
            .semibold()
            .align(TextAlign::Center)
            .no_wrap();
        let initial = match week.rests(day) {
            true => initial.faint(),
            false => initial.muted(),
        };
        container(initial).center().grow(1.0).build()
    }))
}
