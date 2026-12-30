use nix_sources::{Address, Listed, RECOMMENDED, Recommended, StagedSources};
use rikka_app::prelude::*;
use rikka_widgets::column;

use super::{Adding, Found, Repositories, adding, card, recommended_about, title};
use crate::manager::Manager;
use crate::pane;

const MOST_FOUND: usize = 30;

pub(crate) fn view(repositories: &Repositories, sources: &StagedSources) -> Element {
    let text = repositories.entry.text();
    let is_address = Address::read(&text).is_some();
    let query = match is_address {
        true => String::new(),
        false => text.trim().to_lowercase(),
    };
    let suggestions: Vec<Recommended> = RECOMMENDED
        .into_iter()
        .filter(|entry| {
            let about = recommended_about(entry.name);
            sources.named_for(&entry.reference()).is_none()
                && matches(&query, entry.name, entry.title, about)
        })
        .collect();
    let names: Vec<&str> = sources
        .names()
        .into_iter()
        .filter(|name| {
            let about = card::about(name, repositories, sources);
            matches(&query, name, &title(sources, name), about)
        })
        .collect();
    let is_looking = matches!(repositories.adding, Adding::Looking(_));

    scrollable(
        container(
            column! {
                entry(repositories, is_address);
                collapsible(adding::view(&repositories.adding)).fill_width();
                if !names.is_empty() {
                    motion::unfold("added", heading(tr!("packages.repositories.added")));
                    for name in &names {
                        motion::unfold(("known", name), card::known(name, repositories, sources));
                    }
                }
                if !suggestions.is_empty() {
                    motion::unfold(
                        "recommended",
                        heading(tr!("packages.repositories.recommended")),
                    );
                    for entry in &suggestions {
                        motion::unfold(("suggested", entry.name), recommended(entry, is_looking));
                    }
                }
                collapsible(found(&repositories.found, is_looking)).fill_width();
            }
            .gap(Space::SNUG)
            .fill_width(),
        )
        .padding(Inset::xy(14.0, 12.0))
        .fill_width(),
    )
    .fill()
    .build()
}

fn matches(query: &str, name: &str, title: &str, about: Option<Label>) -> bool {
    let about = about.map(|about| about.to_string()).unwrap_or_default();
    query.is_empty()
        || [name, title, about.as_str()]
            .iter()
            .any(|text| text.to_lowercase().contains(query))
}

fn entry(repositories: &Repositories, is_address: bool) -> impl View {
    let (symbol, action) = match is_address {
        true => (MaterialSymbol::ADD, tr!("packages.action.add")),
        false => (
            MaterialSymbol::TRAVEL_EXPLORE,
            tr!("packages.action.search-flakehub"),
        ),
    };
    let is_blank = repositories.entry.text().trim().is_empty();
    row! {
        text_field(&repositories.entry)
            .placeholder(tr!("packages.repositories.entry"))
            .on_change(|manager: &mut Manager| manager.entry_changed())
            .on_submit(|manager: &mut Manager| manager.submit_entry())
            .grow(1.0);
        motion::swap(
            is_address,
            button(
                row! {
                    icon(symbol).extent(Length::px(16.0));
                    text(action).no_wrap();
                }
                .gap(Space::TIGHT)
                .align_items(Align::Center),
            )
            .primary()
            .enabled(!is_blank && !matches!(repositories.adding, Adding::Looking(_)))
            .on_press(|manager: &mut Manager| manager.submit_entry()),
        );
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}

fn heading(title: Label) -> impl View {
    container(text(title).label().semibold()).padding(Inset::xy(2.0, 6.0))
}

fn recommended(entry: &Recommended, is_looking: bool) -> impl View {
    let chosen = *entry;
    card::suggested(
        entry.title.to_owned(),
        recommended_about(entry.name),
        button(text(tr!("packages.action.add")))
            .secondary()
            .small()
            .enabled(!is_looking)
            .on_press(move |manager: &mut Manager| manager.add_recommended(&chosen)),
    )
}

fn found(found: &Found, is_looking: bool) -> Option<Element> {
    let content = match found {
        Found::Nothing => return None,
        Found::Searching => motion::swap(
            "searching",
            pane::busy(tr!("packages.repositories.searching")),
        ),
        Found::Failed(reason) => motion::swap("failed", card::failed(reason)),
        Found::Listed(listed) if listed.is_empty() => motion::swap(
            "none",
            text(tr!("packages.repositories.none-found"))
                .caption()
                .muted(),
        ),
        Found::Listed(listed) => motion::swap(
            "listed",
            column! {
                for entry in listed.iter().take(MOST_FOUND) {
                    self::listed(entry, is_looking);
                }
            }
            .gap(Space::SNUG)
            .fill_width(),
        ),
    };
    Some(
        column! {
            heading(tr!("packages.repositories.found"));
            content;
        }
        .gap(Space::SNUG)
        .fill_width()
        .build(),
    )
}

fn listed(entry: &Listed, is_looking: bool) -> impl View {
    let address = Address::Flake {
        kind: rikka_nix::FlakeKind::Plain,
        reference: entry.reference.clone(),
    };
    let about = (!entry.description.is_empty()).then(|| Label::from(entry.description.clone()));
    card::suggested(
        format!("{}/{}", entry.owner, entry.project),
        about,
        button(text(tr!("packages.action.add")))
            .secondary()
            .small()
            .enabled(!is_looking)
            .on_press(move |manager: &mut Manager| manager.look_at(address.clone())),
    )
}
