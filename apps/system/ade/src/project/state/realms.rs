use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ade_chat::mentioned;
use ade_thread::{Ask, Store};
use rikka_app::prelude::*;
use rikka_assist::App;

use crate::project::realm::{Lifetime, Realm, chat_folder, remove_folder};
use crate::project::runner::Runner;

use super::Project;

impl Project {
    pub(crate) fn realm(&self) -> Realm {
        self.realm
    }

    pub(in crate::project) fn lifetime(&self) -> Lifetime {
        match self.open.is_empty() {
            true => *self.lifetime,
            false => self.lifetime_of(&self.open),
        }
    }

    pub(in crate::project) fn is_blank_chat(&self) -> bool {
        self.realm == Realm::Chat && self.open.is_empty()
    }

    pub(in crate::project) fn toggle_lifetime(&mut self) {
        if !self.is_blank_chat() {
            skip_view();
            return;
        }
        let toggled = match *self.lifetime {
            Lifetime::Kept => Lifetime::Temporary,
            Lifetime::Temporary => Lifetime::Kept,
        };
        self.lifetime.set(toggled);
    }

    pub(super) fn lifetime_of(&self, thread: &str) -> Lifetime {
        match self.temporary.contains(thread) {
            true => Lifetime::Temporary,
            false => Lifetime::Kept,
        }
    }

    pub(super) fn store_of(&self, thread: &str) -> Option<&Store> {
        match self.lifetime_of(thread) {
            Lifetime::Kept => self.store.as_ref(),
            Lifetime::Temporary => None,
        }
    }

    pub(super) fn begun(&mut self, thread: &str) {
        if *self.lifetime == Lifetime::Temporary {
            self.temporary.insert(thread.to_owned());
        }
        self.lifetime.set(Lifetime::Kept);
    }

    pub(super) fn discard_temporary(&mut self, thread: String) {
        if self.lifetime_of(&thread) == Lifetime::Temporary {
            self.delete(thread);
        }
    }

    pub(super) fn release_folder(&mut self, thread: &str) -> Option<PathBuf> {
        if self.realm != Realm::Chat {
            return None;
        }
        let folder = chat_folder(thread, self.lifetime_of(thread));
        if self.temporary.contains(thread) {
            self.temporary.remove(thread);
        }
        folder
    }

    pub(super) fn abandon(&mut self, root: &Path) {
        if self.realm != Realm::Chat {
            return;
        }
        self.workspaces.remove(root);
        let folder = root.to_owned();
        spawn_blocking(move || remove_folder(&folder), |(): ()| skip_view());
    }

    pub(super) fn release_workspaces(&mut self) {
        if self.realm != Realm::Chat {
            return;
        }
        let mut used: BTreeSet<PathBuf> = self
            .runners
            .iter()
            .map(|(_, runner)| Runner::root(runner).to_owned())
            .collect();
        used.extend([self.root.clone(), self.selected_root()]);
        if self.workspaces.keys().any(|root| !used.contains(root)) {
            self.workspaces.retain(|root, _| used.contains(root));
        }
    }

    pub(super) fn pointed_apps(&self, ask: &Ask) -> Vec<App> {
        match self.realm {
            Realm::Chat => Vec::new(),
            Realm::Project => self.apps.mentioned(&mentioned(ask.text())),
        }
    }
}
