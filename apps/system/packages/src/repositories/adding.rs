use nix_sources::Address;
use rikka_app::prelude::*;
use rikka_widgets::column;

use super::{Adding, Offer, card};
use crate::manager::Manager;
use crate::pane;

pub(super) fn view(adding: &Adding) -> Option<Element> {
    let content = match adding {
        Adding::Idle => return None,
        Adding::Looking(name) => motion::swap("looking", looking(name)),
        Adding::Asking(offer) => motion::swap("asking", asking(offer)),
        Adding::Failed(reason) => motion::swap("failed", card::failed(reason)),
    };
    Some(pane::card(content).any())
}

fn looking(name: &str) -> impl View {
    row! {
        pane::busy(tr!("packages.adding.looking", name = name));
        spacer().grow(1.0);
        decline();
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
}

fn asking(offer: &Offer) -> impl View {
    let address = match &offer.address {
        Address::Flake { reference, .. } => reference.to_string(),
        Address::Cache(cache) => cache.url.clone(),
    };
    let facts = offer.shelf.as_deref().map(card::facts);
    let about = offer
        .shelf
        .as_ref()
        .map(|shelf| shelf.outline.description.clone())
        .filter(|about| !about.is_empty());
    let (risk, trust) = match &offer.shelf {
        Some(_) => (tr!("packages.adding.unknown"), !offer.caches.is_empty()),
        None => (tr!("packages.adding.cache-risk"), false),
    };
    column! {
        column! {
            text(offer.name.clone()).heading().semibold();
            text(address).caption().muted();
        }
        .gap(Space::HAIR);
        if let Some(about) = about {
            text(about).label().fill_width();
        }
        if let Some(facts) = facts {
            text(facts).caption().fill_width();
        }
        row! {
            icon(MaterialSymbol::SHIELD)
                .extent(Length::px(16.0))
                .color(palette().warning);
            text(risk).caption().grow(1.0);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width();
        if trust {
            trusting(offer);
        }
        row! {
            spacer().grow(1.0);
            decline();
            button(text(tr!("packages.action.add")))
                .primary()
                .on_press(|manager: &mut Manager| manager.accept_offer());
        }
        .gap(Space::SNUG)
        .fill_width();
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn trusting(offer: &Offer) -> impl View {
    let addresses: Vec<&str> = offer.caches.keys().map(String::as_str).collect();
    row! {
        switch(offer.trusted)
            .control_size(ControlSize::Small)
            .on_toggle(|manager: &mut Manager, on: bool| manager.trust_offer(on));
        column! {
            text(tr!("packages.repository.prebuilt")).label();
            text(addresses.join("  ")).caption().muted();
            text(tr!("packages.repository.prebuilt-risk")).caption().muted();
        }
        .gap(Space::HAIR)
        .grow(1.0);
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
}

fn decline() -> Button {
    button(text(tr!("packages.action.cancel")))
        .ghost()
        .on_press(|manager: &mut Manager| manager.decline_offer())
}
