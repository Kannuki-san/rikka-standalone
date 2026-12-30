use nix_sources::{Shelf, StagedSources};
use rikka_app::prelude::*;
use rikka_widgets::column;

use super::{Reading, Repositories, recommended_about, title};
use crate::manager::Manager;
use crate::pane;

const SYMBOL: f32 = 20.0;
const SPINNER: f32 = 15.0;
const SELECTED: f32 = 1.5;

pub(super) fn known(name: &str, repositories: &Repositories, sources: &StagedSources) -> impl View {
    let is_selected = repositories.selected.as_deref() == Some(name);
    let is_flake = sources.flake(name).is_some();
    let (symbol, tint) = match (sources.is_leaving(name), sources.is_used(name)) {
        (true, _) => (MaterialSymbol::DO_NOT_DISTURB_ON, palette().danger),
        (false, true) => (MaterialSymbol::CHECK_CIRCLE, palette().success),
        (false, false) if is_flake => (MaterialSymbol::HUB, palette().text_muted),
        (false, false) => (MaterialSymbol::CLOUD_DOWNLOAD, palette().text_muted),
    };
    let state = match (sources.is_leaving(name), sources.is_used(name)) {
        (true, _) => Some(tr!("packages.state.removing")),
        (false, true) => Some(tr!("packages.repositories.in-use")),
        (false, false) => None,
    };
    let trailing = repositories.readings.get(name).map(progress);
    let pressed = name.to_owned();
    container(
        row! {
            motion::mark(
                (sources.is_leaving(name), sources.is_used(name)),
                icon(symbol).extent(Length::px(SYMBOL)).color(tint),
            );
            column! {
                text(title(sources, name)).label().semibold();
                if let Some(about) = about(name, repositories, sources) {
                    motion::swap("about", text(about).caption().muted());
                }
            }
            .gap(Space::HAIR)
            .grow(1.0);
            if let Some(state) = state {
                motion::mark(state.to_string(), badge(state).tint(tint));
            }
            if let Some(trailing) = trailing {
                trailing;
            }
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
    .surface()
    .radius(Corner::Panel)
    .border(
        SELECTED,
        match is_selected {
            true => palette().accent,
            false => Color::TRANSPARENT,
        },
    )
    .padding(Space::NORMAL)
    .on_press(move |manager: &mut Manager| manager.select_repository(&pressed))
    .fill_width()
}

fn progress(reading: &Reading) -> Element {
    match reading {
        Reading::Underway { .. } => motion::swap("reading", spinner().extent(Length::px(SPINNER))),
        Reading::Failed { .. } => motion::swap(
            "failed",
            icon(MaterialSymbol::ERROR)
                .extent(Length::px(SYMBOL))
                .color(palette().danger),
        ),
        Reading::Ready(shelf) => motion::swap(
            "ready",
            text(tr!(
                "packages.found",
                count = &shelf.catalog.len().to_string()
            ))
            .caption()
            .muted()
            .no_wrap(),
        ),
    }
}

pub(super) fn about(
    name: &str,
    repositories: &Repositories,
    sources: &StagedSources,
) -> Option<Label> {
    let recommended = sources
        .flake(name)
        .and_then(|flake| nix_sources::Recommended::of(&flake.reference))
        .and_then(|entry| recommended_about(entry.name));
    if recommended.is_some() {
        return recommended;
    }
    if sources.flake(name).is_none() {
        return Some(tr!("packages.repositories.cache-only"));
    }
    let shelf = repositories.shelf(name)?;
    let description = &shelf.outline.description;
    (!description.is_empty()).then(|| Label::from(description.clone()))
}

pub(super) fn facts(shelf: &Shelf) -> String {
    let outline = &shelf.outline;
    let counted = [
        (shelf.catalog.len(), "packages.repositories.packages"),
        (outline.features.len(), "packages.repositories.features"),
        (outline.kernels.len(), "packages.repositories.kernels"),
    ];
    counted
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, key)| tr!(key, count = &count.to_string()).to_string())
        .collect::<Vec<String>>()
        .join(" · ")
}

pub(super) fn suggested(title: String, about: Option<Label>, action: Button) -> impl View {
    pane::card(
        row! {
            column! {
                text(title).label().semibold();
                if let Some(about) = about {
                    text(about).caption().muted();
                }
            }
            .gap(Space::HAIR)
            .grow(1.0);
            action;
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
}

pub(super) fn failed(reason: &str) -> impl View {
    row! {
        icon(MaterialSymbol::ERROR)
            .extent(Length::px(16.0))
            .color(palette().danger);
        text(reason.to_owned()).caption().grow(1.0);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}
