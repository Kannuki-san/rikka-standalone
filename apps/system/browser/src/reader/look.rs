use browser_preferences::{ReaderStyle, ReaderTheme};
use browser_reader::{Article, Labels, Look, Palette};
use jiff::civil::Date;
use rikka_app::prelude::*;

use crate::internal::days::full_date;

pub(crate) fn look(style: ReaderStyle, dark: bool) -> Look {
    let palette = match style.theme {
        ReaderTheme::Auto if dark => Palette::Dark,
        ReaderTheme::Auto | ReaderTheme::Light => Palette::Light,
        ReaderTheme::Sepia => Palette::Sepia,
        ReaderTheme::Dark => Palette::Dark,
    };
    Look {
        palette,
        typeface: style.typeface,
        size: style.size,
        width: style.width,
        spacing: style.spacing,
    }
}

pub(crate) fn labels(article: &Article) -> Labels {
    let minutes = article.reading().minutes.to_string();
    Labels {
        reading_time: Some(tr!("browser.reader.minutes", minutes = &minutes).to_string()),
        published: published_day(article).or_else(|| article.published().map(str::to_owned)),
    }
}

fn published_day(article: &Article) -> Option<String> {
    let day = article.published_date()?;
    let (year, month, day) = (
        i16::try_from(day.year).ok()?,
        i8::try_from(day.month).ok()?,
        i8::try_from(day.day).ok()?,
    );
    Date::new(year, month, day).ok().map(full_date)
}
