use std::sync::Arc;

use files_core::{Location, SCHEME_TRASH};
use files_vfs::Task as Job;
use rikka_app::prelude::*;
use rikka_file_operations::Store as _;

use crate::browsing::{Browsing, Commands, Rows, Sheet};
use crate::window::WindowState;
use crate::wording;

impl WindowState {
    pub(super) fn trash_items(&self, rows: &mut Rows) {
        let tab = self.tabs.active();
        let holds_items = !tab.rows().is_empty() || tab.finding().has_query();
        if tab.folder_allows().empty && holds_items {
            self.empty_trash_item(rows);
            rows.rule();
        }
    }

    pub(super) fn empty_trash_item(&self, rows: &mut Rows) {
        if self.jobs.showing().is_some() {
            return;
        }
        rows.command(
            tr!("files.menu.empty-trash"),
            MaterialSymbol::DELETE_FOREVER,
            WindowState::empty_trash,
        );
    }

    pub(super) fn restore(&mut self) {
        let items = self.tabs.active().selection();
        self.run(Job::Restore { items });
    }

    fn empty_trash(&mut self) {
        let vfs = Arc::clone(&self.services.vfs);
        spawn_blocking(
            move || {
                let trashed = vfs.walk(&Location::root_of(SCHEME_TRASH))?;
                Ok(trashed.into_iter().map(|entry| entry.location).collect())
            },
            |window: &mut WindowState, trashed: Result<Vec<Location>, files_vfs::Error>| {
                let is_occupied =
                    window.jobs.showing().is_some() || window.dialog.showing().is_some();
                if window.tabs.is_empty() || is_occupied {
                    return;
                }
                match trashed {
                    Ok(items) => window.show_sheet(Sheet::EmptyTrash { items }),
                    Err(error) => window.fail(wording::failure(&error)),
                }
            },
        );
    }
}
