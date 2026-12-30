use std::sync::Arc;

use files_core::{Entry, Location};
use files_find::{Batch, Completion, Report, Round};
use rikka_app::prelude::*;
use rikka_file_operations::Store;
use rikka_ui::spawn_blocking;

use crate::listing::{self, Described};
use crate::services::ViewOption;
use crate::tab::Scope;
use crate::window::WindowState;

impl WindowState {
    pub(crate) fn search(&mut self) {
        if self.tabs.active_mut().finding_mut().query_changed() {
            self.start_search(self.tabs.active_id());
        }
    }

    pub(super) fn toggle_search_contents(&mut self) {
        self.services.toggle(ViewOption::SearchContents);
    }

    pub(super) fn start_search(&mut self, id: u64) {
        let scope = Scope {
            hidden: self.services.is_on(ViewOption::Hidden),
            contents: self.services.is_on(ViewOption::SearchContents),
        };
        let sender = self.sender.clone();
        let Some(tab) = self.tabs.by_id_mut(id) else {
            return;
        };
        let at = tab.at().clone();
        let started = tab.finding_mut().start(&at, scope, move |report: Report| {
            sender
                .send(move |window: &mut WindowState| window.search_reported(id, report))
                .ok();
        });
        if !started {
            self.read(id);
            return;
        }
        tab.show_hits_only(&self.services);
        if self.tabs.active_id() == id {
            self.thumbnails();
        }
    }

    fn search_reported(&mut self, id: u64, report: Report) {
        let Some(tab) = self.tabs.by_id_mut(id) else {
            return;
        };
        let Some(Batch {
            round,
            found,
            completion,
        }) = tab.finding_mut().hear(report)
        else {
            skip_view();
            return;
        };
        if completion == Some(Completion::Truncated) {
            tab.fail(tr!("files.error.too-many").to_string());
        }
        if found.is_empty() {
            return;
        }
        let searched = tab.at().clone();
        let vfs = Arc::clone(&self.services.vfs);
        let mime = Arc::clone(&self.services.mime);
        spawn_blocking(
            move || {
                let entries = found.iter().filter_map(|at| vfs.stat(at).ok()).collect();
                listing::described(&mime, &searched, entries)
            },
            move |window: &mut WindowState, hits: Vec<Described>| window.hits(id, round, hits),
        );
    }

    fn hits(&mut self, id: u64, round: Round, hits: Vec<Described>) {
        let Some(tab) = self
            .tabs
            .by_id_mut(id)
            .filter(|tab| tab.finding().is_current(round))
        else {
            skip_view();
            return;
        };
        tab.append(hits);
        if self.tabs.active_id() == id {
            self.thumbnails();
        }
    }

    pub(super) fn recheck_hits(&mut self, id: u64) {
        let Some(tab) = self.tabs.by_id(id) else {
            return;
        };
        let round = tab.finding().round();
        let shown = tab.locations();
        listing::stat_entries(
            &self.services,
            shown.clone(),
            move |window: &mut WindowState, present: Vec<Entry>| {
                window.hits_rechecked(id, round, &shown, present);
            },
        );
    }

    fn hits_rechecked(&mut self, id: u64, round: Round, shown: &[Location], present: Vec<Entry>) {
        let Some(tab) = self
            .tabs
            .by_id_mut(id)
            .filter(|tab| tab.finding().is_current(round))
        else {
            skip_view();
            return;
        };
        tab.drop_missing(shown, &present);
        self.update_entries(id, present);
    }
}
