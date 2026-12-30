use std::collections::BTreeSet;
use std::sync::Arc;

use nix_sources::{Kernel, Shelf, StagedSources};
use rikka_app::prelude::*;
use rikka_nix::{Caches, Flake, FlakeRef};
use rikka_widgets::column;

use super::{Reading, Repositories, card, features, offered_caches, title};
use crate::manager::Manager;
use crate::pane;

pub(crate) fn view(
    name: &str,
    repositories: &Repositories,
    sources: &StagedSources,
    busy: bool,
) -> impl View {
    let is_leaving = sources.is_leaving(name);
    let enabled = !busy && !is_leaving;
    let shelf = repositories.shelf(name);
    let flake = sources.flake(name);
    let progress = match repositories.readings.get(name) {
        Some(Reading::Underway { .. }) => Some(motion::swap(
            "reading",
            pane::busy(tr!("packages.repository.reading")),
        )),
        Some(Reading::Failed { reason, .. }) => Some(motion::swap("failed", unread(name, reason))),
        Some(Reading::Ready(_)) | None => None,
    };
    let body = column! {
        header(name, repositories, sources, shelf);
        if is_leaving {
            motion::unfold("restore", restore(name, busy));
        }
        if let Some(progress) = progress {
            progress;
        }
        if let Some(shelf) = shelf {
            if !shelf.catalog.is_empty() {
                motion::unfold("browse", browse(name, shelf));
            }
            if !shelf.outline.features.is_empty() {
                motion::unfold(
                    "features",
                    section(
                        tr!("packages.repository.features"),
                        column! {
                            text(tr!("packages.repository.features-risk")).caption().muted();
                            features::view(name, &shelf.outline, repositories, sources, enabled);
                        }
                        .gap(Space::NORMAL)
                        .fill_width(),
                    ),
                );
            }
            if let Some(flake) = flake.filter(|_| !shelf.outline.kernels.is_empty()) {
                motion::unfold("kernel", kernel(name, flake, &shelf.outline.kernels, enabled));
            }
        }
        match flake {
            Some(flake) => motion::swap(
                "options",
                options(name, flake, shelf, sources, enabled),
            ),
            None => motion::swap("caches", caches(name, sources)),
        };
        if !is_leaving {
            motion::unfold("remove", remove(name, busy));
        }
    };
    scrollable(
        container(body.gap(Space::ROOMY).fill_width())
            .padding(Inset::xy(18.0, 18.0))
            .fill_width(),
    )
    .fill()
}

fn header(
    name: &str,
    repositories: &Repositories,
    sources: &StagedSources,
    shelf: Option<&Arc<Shelf>>,
) -> impl View {
    let updated = shelf
        .and_then(|shelf| shelf.outline.last_modified)
        .map(rikka_format::format_timestamp);
    let page = sources
        .flake(name)
        .and_then(|flake| web_page(&flake.reference));
    column! {
        text(title(sources, name)).title().semibold();
        if let Some(about) = card::about(name, repositories, sources) {
            text(about).label().fill_width();
        }
        if let Some(updated) = updated {
            text(tr!("packages.repository.updated", when = &updated))
                .caption()
                .muted();
        }
        if let Some(page) = page {
            pane::link(page);
        }
    }
    .gap(Space::TIGHT)
    .fill_width()
}

fn web_page(reference: &FlakeRef) -> Option<String> {
    let text = reference.as_str();
    let whole = text.split('?').next().unwrap_or(text);
    if let Some((_, path)) = whole.split_once("flakehub.com/f/") {
        let project = path.strip_suffix("/*.tar.gz")?;
        return Some(format!("https://flakehub.com/flake/{project}"));
    }
    if let Some(page) = whole.strip_prefix("git+") {
        return Some(page.to_owned());
    }
    let (forge, path) = whole.split_once(':')?;
    let host = match forge {
        "github" => "github.com",
        "gitlab" => "gitlab.com",
        "sourcehut" => "git.sr.ht",
        _ => return None,
    };
    let mut segments = path.split('/');
    let (owner, repository) = (segments.next()?, segments.next()?);
    Some(format!(
        "https://{host}/{}/{repository}",
        owner.replace("%2F", "/")
    ))
}

fn restore(name: &str, busy: bool) -> impl View {
    let name = name.to_owned();
    pane::strip(
        MaterialSymbol::DO_NOT_DISTURB_ON,
        palette().danger,
        tr!("packages.repository.leaving"),
        button(text(tr!("packages.action.revert")))
            .small()
            .enabled(!busy)
            .on_press(move |manager: &mut Manager| manager.restore_repository(&name)),
    )
}

fn unread(name: &str, reason: &str) -> impl View {
    let name = name.to_owned();
    pane::strip(
        MaterialSymbol::ERROR,
        palette().danger,
        reason.to_owned(),
        button(text(tr!("packages.action.retry")))
            .small()
            .on_press(move |manager: &mut Manager| manager.retry_repository(&name)),
    )
}

fn browse(name: &str, shelf: &Shelf) -> impl View {
    let name = name.to_owned();
    button(text(tr!(
        "packages.action.browse",
        count = &shelf.catalog.len().to_string()
    )))
    .primary()
    .on_press(move |manager: &mut Manager| manager.browse_repository(&name))
}

fn kernel(name: &str, flake: &Flake, kernels: &[Kernel], enabled: bool) -> impl View {
    let chosen = flake
        .kernel
        .as_ref()
        .and_then(|chosen| {
            kernels
                .iter()
                .position(|kernel| kernel.attribute == *chosen)
        })
        .map_or(0, |at| at + 1);
    let offered: Vec<Label> = std::iter::once(tr!("packages.repository.own-kernel"))
        .chain(
            kernels
                .iter()
                .map(|kernel| Label::from(format!("{}  {}", kernel.attribute, kernel.version))),
        )
        .collect();
    let attributes: Vec<String> = kernels
        .iter()
        .map(|kernel| kernel.attribute.clone())
        .collect();
    let name = name.to_owned();
    section(
        tr!("packages.repository.kernel"),
        column! {
            combo(chosen)
                .options(offered)
                .enabled(enabled)
                .on_select(move |manager: &mut Manager, index: usize| {
                    let kernel = index
                        .checked_sub(1)
                        .and_then(|at| attributes.get(at))
                        .cloned();
                    manager.set_kernel(&name, kernel);
                })
                .fill_width();
            text(tr!("packages.repository.kernel-restart")).caption().muted();
        }
        .gap(Space::SNUG)
        .fill_width(),
    )
}

fn options(
    name: &str,
    flake: &Flake,
    shelf: Option<&Arc<Shelf>>,
    sources: &StagedSources,
    enabled: bool,
) -> impl View {
    let nothing = Caches::new();
    let trusted = sources.get(name).map_or(&nothing, |source| &source.caches);
    let outline = shelf.map(|shelf| &shelf.outline);
    let offered = offered_caches(&flake.reference, outline, trusted);
    let holding = name.to_owned();
    pane::card(
        column! {
            for (address, keys) in offered {
                motion::unfold(
                    ("cache", &address),
                    cache(name, &address, keys, trusted.get(&address), enabled),
                );
            }
            choice(
                tr!("packages.repository.hold"),
                vec![tr!("packages.repository.hold-effect")],
                switch(flake.held)
                    .control_size(ControlSize::Small)
                    .enabled(enabled && !flake.is_idle())
                    .on_toggle(move |manager: &mut Manager, on: bool| {
                        manager.hold_repository(&holding, on);
                    }),
            );
        }
        .gap(Space::ROOMY)
        .fill_width(),
    )
}

fn cache(
    name: &str,
    address: &str,
    keys: BTreeSet<String>,
    trusted: Option<&BTreeSet<String>>,
    enabled: bool,
) -> impl View {
    let mut details = vec![
        Label::from(address.to_owned()),
        tr!("packages.repository.prebuilt-risk"),
    ];
    if trusted.is_some_and(|trusted| !keys.is_subset(trusted)) {
        details.push(tr!("packages.repository.key-changed"));
    }
    let (name, address) = (name.to_owned(), address.to_owned());
    choice(
        tr!("packages.repository.prebuilt"),
        details,
        switch(trusted.is_some())
            .control_size(ControlSize::Small)
            .enabled(enabled)
            .on_toggle(move |manager: &mut Manager, on: bool| {
                manager.trust_cache(&name, &address, on.then(|| keys.clone()));
            }),
    )
}

fn choice(title: Label, details: Vec<Label>, control: Switch) -> impl View {
    row! {
        column! {
            text(title).label();
            for detail in details {
                text(detail).caption().muted();
            }
        }
        .gap(Space::HAIR)
        .grow(1.0);
        control;
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
}

fn caches(name: &str, sources: &StagedSources) -> impl View {
    let caches = sources.get(name).map(|source| &source.caches);
    pane::card(
        column! {
            for (address, keys) in caches.into_iter().flatten() {
                text(address.clone()).label();
                for key in keys {
                    text(key.clone()).caption().muted();
                }
            }
            text(tr!("packages.repository.prebuilt-risk")).caption().muted();
        }
        .gap(Space::SNUG)
        .fill_width(),
    )
}

fn remove(name: &str, busy: bool) -> impl View {
    let name = name.to_owned();
    row! {
        button(text(tr!("packages.action.remove-repository")))
            .danger()
            .enabled(!busy)
            .on_press(move |manager: &mut Manager| manager.remove_repository(&name));
    }
    .fill_width()
}
