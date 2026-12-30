use nixpkgs_search::Package;
use rikka_app::prelude::*;
use rikka_widgets::column;

use crate::listing::Line;
use crate::manager::Manager;
use crate::package_id::PackageId;
use crate::pane::{card, details, link};

pub(crate) fn view(
    line: &Line<'_>,
    package: Option<&Package>,
    repository: Option<String>,
    busy: bool,
) -> impl View {
    let body = match package {
        None => column! {
            header(line, repository);
            actions(line, busy);
            status_page(MaterialSymbol::SEARCH_OFF, missing(line))
                .tint(palette().warning);
        },
        Some(found) => column! {
            header(line, repository);
            actions(line, busy);
            if !found.description.is_empty() {
                text(found.description.clone())
                    .label()
                    .color(palette().text)
                    .line_height(20.0)
                    .fill_width();
            }
            metadata(found);
            if !found.about.is_empty() {
                about(found);
            }
            maintainers(found);
            homepages(found);
        },
    };

    scrollable(
        container(body.gap(Space::ROOMY).fill_width())
            .padding(Inset::xy(18.0, 18.0))
            .fill_width(),
    )
    .fill()
}

fn missing(line: &Line<'_>) -> Label {
    match line.source {
        Some(source) => tr!("packages.detail.not-in-repository", name = &**source),
        None => tr!("packages.detail.unknown"),
    }
}

fn header(line: &Line<'_>, repository: Option<String>) -> impl View {
    column! {
        text(line.title.to_owned()).title().semibold();
        row! {
            if !line.version.is_empty() {
                text(line.version.to_owned()).label().muted();
            }
            if let Some(label) = line.mark.label() {
                motion::mark(
                    label.to_string(),
                    badge(label.to_string()).tint(line.mark.tint(&palette())),
                );
            }
            if line.unfree {
                badge(tr!("packages.detail.unfree")).tint(palette().warning);
            }
            if let Some(repository) = repository {
                badge(repository);
            }
        }
        .gap(Space::SNUG)
        .align_items(Align::Center);
    }
    .gap(Space::TIGHT)
    .fill_width()
}

fn actions(line: &Line<'_>, busy: bool) -> impl View {
    row! {
        motion::swap(line.mark.is_included(), choice(line, busy));
        if line.mark.is_pending() {
            motion::unfold("revert", revert(line.package_id(), busy));
        }
    }
    .gap(Space::SNUG)
    .fill_width()
}

fn choice(line: &Line<'_>, busy: bool) -> Button {
    let package = line.package_id();
    match line.mark.is_included() {
        true => button(text(tr!("packages.action.remove")))
            .danger()
            .enabled(!busy)
            .on_press(move |manager: &mut Manager| manager.exclude(&package)),
        false => button(text(tr!("packages.action.install")))
            .primary()
            .enabled(!busy)
            .on_press(move |manager: &mut Manager| manager.include(&package)),
    }
}

fn revert(package: PackageId, busy: bool) -> Button {
    button(text(tr!("packages.action.revert")))
        .ghost()
        .enabled(!busy)
        .on_press(move |manager: &mut Manager| manager.revert(&package))
}

fn metadata(found: &Package) -> Option<impl View> {
    let mut rows: Vec<(Label, String)> = Vec::new();
    if !found.name.is_empty() {
        rows.push((tr!("packages.detail.name"), found.name.clone()));
    }
    if !found.licenses.is_empty() {
        rows.push((
            tr!("packages.detail.licences"),
            joined(found.licenses.iter().map(|licence| licence.label())),
        ));
    }
    if let Some(main) = &found.main_program {
        rows.push((tr!("packages.detail.main-program"), main.clone()));
    }
    if !found.outputs.is_empty() {
        rows.push((
            tr!("packages.detail.outputs"),
            joined(found.outputs.iter().map(String::as_str)),
        ));
    }
    if !found.platforms.is_empty() {
        rows.push((
            tr!("packages.detail.platforms"),
            found.platforms.len().to_string(),
        ));
    }
    if let Some(position) = &found.position {
        rows.push((tr!("packages.detail.definition"), position.clone()));
    }
    if rows.is_empty() {
        return None;
    }
    Some(card(details(rows)))
}

fn about(found: &Package) -> impl View {
    card(
        column! {
            text(tr!("packages.detail.about")).label().semibold();
            text(found.about.clone())
                .caption()
                .muted()
                .line_height(19.0)
                .fill_width();
        }
        .gap(Space::SNUG)
        .fill_width(),
    )
}

fn maintainers(found: &Package) -> Option<impl View> {
    let people: Vec<&str> = found
        .maintainers
        .iter()
        .filter_map(nixpkgs_search::Maintainer::label)
        .collect();
    if people.is_empty() && found.teams.is_empty() {
        return None;
    }

    let mut rows: Vec<(Label, String)> = Vec::new();
    if !people.is_empty() {
        rows.push((
            tr!("packages.detail.maintainers"),
            joined(people.into_iter()),
        ));
    }
    for team in &found.teams {
        rows.push((
            tr!("packages.detail.team"),
            match team.scope.is_empty() {
                true => team.name.clone(),
                false => format!("{} — {}", team.name, team.scope),
            },
        ));
    }
    Some(card(details(rows)))
}

fn homepages(found: &Package) -> Option<impl View> {
    if found.homepages.is_empty() {
        return None;
    }
    Some(
        column! {
            for page in &found.homepages {
                link(page.clone());
            }
        }
        .gap(Space::TIGHT)
        .fill_width(),
    )
}

fn joined<'a>(entries: impl Iterator<Item = &'a str>) -> String {
    entries.collect::<Vec<&str>>().join("  ")
}
