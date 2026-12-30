use nix_sources::{Feature, Outline, StagedSources};
use rikka_app::prelude::*;
use rikka_widgets::column;

use super::Repositories;
use crate::manager::Manager;

const FILTERED_FROM: usize = 12;
const MOST_SHOWN: usize = 40;

pub(super) fn view(
    name: &str,
    outline: &Outline,
    repositories: &Repositories,
    sources: &StagedSources,
    enabled: bool,
) -> impl View {
    let filter = repositories.filter.text().trim().to_lowercase();
    let mut matching: Vec<&Feature> = outline
        .features
        .iter()
        .filter(|feature| {
            filter.is_empty()
                || feature.title().to_lowercase().contains(&filter)
                || feature.about.to_lowercase().contains(&filter)
        })
        .collect();
    matching.sort_by_key(|feature| !sources.has_feature(name, feature));
    let hidden = matching.len().saturating_sub(MOST_SHOWN);
    column! {
        if outline.features.len() > FILTERED_FROM {
            search_field(&repositories.filter)
                .control_size(ControlSize::Small)
                .on_change(motion::reshape)
                .fill_width();
        }
        for feature in matching.into_iter().take(MOST_SHOWN) {
            motion::unfold(
                (&feature.module, &feature.option),
                entry(name, feature, sources.has_feature(name, feature), enabled),
            );
        }
        if hidden > 0 {
            text(tr!("packages.repository.more", count = &hidden.to_string()))
                .caption()
                .muted();
        }
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn entry(name: &str, feature: &Feature, on: bool, enabled: bool) -> impl View {
    let (name, chosen) = (name.to_owned(), feature.clone());
    row! {
        column! {
            text(feature.title().to_owned()).label();
            if !feature.about.is_empty() {
                text(feature.about.clone()).caption().muted();
            }
        }
        .gap(Space::HAIR)
        .grow(1.0);
        switch(on)
            .control_size(ControlSize::Small)
            .enabled(enabled)
            .on_toggle(move |manager: &mut Manager, on: bool| {
                manager.set_feature(&name, &chosen, on);
            });
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
}
