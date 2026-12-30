use std::collections::BTreeSet;
use std::sync::Arc;

use nix_sources::{
    Address, Error, Feature, Listed, Recommended, Shelf, probe_cache, search_flakehub, unused_name,
};
use rikka_app::prelude::*;
use rikka_nix::{Caches, Flake, Source};

use super::Manager;
use crate::repositories::{self, Adding, Found, Offer, Reading, offered_caches};
use crate::section::Section;

const LOOKING: &str = "packages.repositories.looking";
const FINDING: &str = "packages.repositories.finding";

enum Looked {
    Shelf(Box<Shelf>),
    Cache(Caches),
}

impl Manager {
    pub(crate) fn entry_changed(&mut self) {
        motion::reshape();
        if !matches!(self.repositories.adding, Adding::Asking(_)) {
            self.stop_looking();
        }
        self.stop_finding();
    }

    fn stop_looking(&mut self) {
        cancel(LOOKING);
        self.repositories.looking.stop();
        self.repositories.adding = Adding::Idle;
    }

    fn stop_finding(&mut self) {
        cancel(FINDING);
        self.repositories.searching.stop();
        self.repositories.found = Found::Nothing;
    }

    pub(crate) fn submit_entry(&mut self) {
        let text = self.repositories.entry.text();
        if text.trim().is_empty() {
            return;
        }
        match Address::read(&text) {
            Some(address) => self.look_at(address),
            None => self.search_directory(text),
        }
    }

    fn search_directory(&mut self, text: String) {
        motion::reshape();
        self.repositories.found = Found::Searching;
        let cancel = self.repositories.searching.renew();
        spawn_blocking_keyed(
            FINDING,
            move || search_flakehub(&text, &cancel),
            |manager: &mut Manager, found: nix_sources::Result<Vec<Listed>>| {
                motion::reshape();
                manager.repositories.found = match found {
                    Ok(listed) => Found::Listed(listed),
                    Err(Error::Cancelled) => Found::Nothing,
                    Err(error) => Found::Failed(error.to_string()),
                };
            },
        );
    }

    pub(crate) fn add_recommended(&mut self, entry: &Recommended) {
        self.look_at(Address::Flake {
            kind: entry.kind,
            reference: entry.reference(),
        });
    }

    pub(crate) fn look_at(&mut self, address: Address) {
        if let Some(name) = self.already_added(&address) {
            self.clear_entry();
            self.select_repository(&name);
            return;
        }
        let Some(shelves) = self.repositories.shelves.clone() else {
            return;
        };
        motion::reshape();
        self.repositories.adding = Adding::Looking(self.unused_name(&address));
        let cancel = self.repositories.looking.renew();
        spawn_blocking_keyed(
            LOOKING,
            move || {
                let looked = match &address {
                    Address::Flake { kind, reference } => shelves
                        .newest(*kind, reference, &cancel)
                        .map(|shelf| Looked::Shelf(Box::new(shelf))),
                    Address::Cache(cache) => probe_cache(cache, &cancel).map(Looked::Cache),
                };
                (address, looked)
            },
            |manager: &mut Manager, (address, looked): (Address, nix_sources::Result<Looked>)| {
                manager.looked(address, looked);
            },
        );
    }

    fn unused_name(&self, address: &Address) -> String {
        let sources = self.plan.sources();
        unused_name(address, |name| sources.get(name).is_some())
    }

    fn already_added(&self, address: &Address) -> Option<String> {
        let sources = self.plan.sources();
        let name = match address {
            Address::Flake { reference, .. } => sources.named_for(reference),
            Address::Cache(cache) => sources.names().into_iter().find(|name| {
                sources.get(name).is_some_and(|source| {
                    source.flake.is_none() && source.caches.contains_key(&cache.url)
                })
            }),
        };
        name.map(str::to_owned)
    }

    fn looked(&mut self, address: Address, looked: nix_sources::Result<Looked>) {
        motion::reshape();
        let looked = match looked {
            Ok(looked) => looked,
            Err(Error::Cancelled) => {
                self.repositories.adding = Adding::Idle;
                return;
            }
            Err(error) => {
                self.repositories.adding = Adding::Failed(error.to_string());
                return;
            }
        };
        let mut is_vouched_for = false;
        let (shelf, caches) = match looked {
            Looked::Shelf(shelf) => {
                let caches = match &address {
                    Address::Flake { reference, .. } => {
                        is_vouched_for = Recommended::of(reference)
                            .is_some_and(|entry| entry.vouches_for(&shelf.outline.caches));
                        offered_caches(reference, Some(&shelf.outline), &Caches::new())
                    }
                    Address::Cache(_) => Caches::new(),
                };
                (Some(Arc::from(shelf)), caches)
            }
            Looked::Cache(caches) => (None, caches),
        };
        let offer = Offer {
            name: self.unused_name(&address),
            trusted: is_vouched_for || shelf.is_none(),
            address,
            shelf,
            caches,
        };
        match is_vouched_for {
            true => self.accept(offer),
            false => self.repositories.adding = Adding::Asking(offer),
        }
    }

    pub(crate) fn trust_offer(&mut self, trusted: bool) {
        if let Adding::Asking(offer) = &mut self.repositories.adding {
            offer.trusted = trusted;
        }
    }

    pub(crate) fn decline_offer(&mut self) {
        motion::reshape();
        self.stop_looking();
    }

    pub(crate) fn accept_offer(&mut self) {
        motion::reshape();
        if let Adding::Asking(offer) = std::mem::take(&mut self.repositories.adding) {
            self.accept(offer);
        }
    }

    fn accept(&mut self, offer: Offer) {
        let name = self.unused_name(&offer.address);
        let flake = match (offer.address, &offer.shelf) {
            (Address::Flake { kind, reference }, Some(shelf)) => {
                Some(Flake::new(kind, reference, shelf.locked.clone()))
            }
            _ => None,
        };
        let caches = match offer.trusted {
            true => offer.caches,
            false => Caches::new(),
        };
        self.plan
            .sources_mut()
            .know(&name, Source { flake, caches });
        if let Some(shelf) = offer.shelf {
            self.repositories
                .readings
                .insert(name.clone(), Reading::Ready(shelf));
        }
        self.repositories.adding = Adding::Idle;
        self.clear_entry();
        self.sources_moved();
        self.select_repository(&name);
    }

    fn clear_entry(&mut self) {
        self.repositories.entry.set_text("");
        self.stop_finding();
    }

    pub(crate) fn select_repository(&mut self, name: &str) {
        if self.repositories.selected.as_deref() == Some(name) {
            return;
        }
        motion::reshape();
        self.repositories.selected = Some(name.to_owned());
        self.repositories.filter.set_text("");
    }

    pub(crate) fn remove_repository(&mut self, name: &str) {
        motion::reshape();
        self.plan.sources_mut().remove(name);
        self.sources_moved();
    }

    pub(crate) fn restore_repository(&mut self, name: &str) {
        motion::reshape();
        self.plan.sources_mut().restore(name);
        self.sources_moved();
    }

    pub(crate) fn set_feature(&mut self, name: &str, feature: &Feature, on: bool) {
        motion::reshape();
        self.plan.sources_mut().set_feature(name, feature, on);
    }

    pub(crate) fn set_kernel(&mut self, name: &str, kernel: Option<String>) {
        motion::reshape();
        self.plan.sources_mut().set_kernel(name, kernel);
        self.check_builds();
    }

    pub(crate) fn hold_repository(&mut self, name: &str, held: bool) {
        motion::reshape();
        self.plan.sources_mut().set_held(name, held);
    }

    pub(crate) fn trust_cache(
        &mut self,
        name: &str,
        address: &str,
        keys: Option<BTreeSet<String>>,
    ) {
        motion::reshape();
        self.plan.sources_mut().trust_cache(name, address, keys);
        self.keep_library();
    }

    pub(crate) fn browse_repository(&mut self, name: &str) {
        self.search.query().set_text("");
        self.search.set_scope(Some(Arc::from(name)));
        self.open_section(Section::Search);
        self.find();
    }

    pub(crate) fn leave_scope(&mut self) {
        motion::reshape();
        self.search.set_scope(None);
        self.find();
    }

    pub(crate) fn repository_title(&self, name: &str) -> String {
        repositories::title(self.plan.sources(), name)
    }
}
