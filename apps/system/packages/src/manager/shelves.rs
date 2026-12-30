use std::sync::Arc;

use nix_sources::{Error, Known, Library, Shelf};
use nixpkgs_search::Cancel;
use rikka_app::prelude::*;
use rikka_nix::{Flake, FlakeKind, LockedRef};

use super::Manager;
use crate::cancel_guard::CancelGuard;
use crate::platform;
use crate::repositories::{Adding, Reading};

const REFRESHED_EVERY: u64 = 24 * 60 * 60;

struct Wanted {
    name: String,
    kind: FlakeKind,
    locked: LockedRef,
    cancel: Cancel,
}

impl Manager {
    pub(super) fn open_library(&mut self) {
        match platform::shelves() {
            Ok(shelves) => self.repositories.shelves = Some(shelves),
            Err(error) => {
                self.error = Some(error.into());
                return;
            }
        }
        spawn_blocking(
            || platform::library().map(Library::open),
            |manager: &mut Manager, opened: rikka_dirs::Result<Library>| match opened {
                Ok(library) => manager.library_opened(library),
                Err(error) => manager.error = Some(error.into()),
            },
        );
    }

    fn library_opened(&mut self, library: Library) {
        let sources = self.plan.sources_mut();
        for (name, known) in library.known() {
            if sources.get(name).is_none() {
                sources.know(name, known.source());
            }
        }
        self.repositories.library = Some(library);
        self.sources_moved();
    }

    pub(super) fn sources_moved(&mut self) {
        let sources = self.plan.sources();
        let names = sources.names();
        self.repositories
            .readings
            .retain(|name, _| names.contains(name.as_str()));
        if let Some(selected) = &self.repositories.selected
            && !names.contains(selected.as_str())
        {
            self.repositories.selected = None;
        }
        if self
            .search
            .scope()
            .is_some_and(|scope| !names.contains(&**scope))
        {
            self.search.set_scope(None);
        }
        let moved: Vec<(String, FlakeKind, LockedRef)> = names
            .into_iter()
            .filter_map(|name| {
                let flake = sources.flake(name)?;
                let is_read = self
                    .repositories
                    .readings
                    .get(name)
                    .is_some_and(|reading| *reading.locked() == flake.locked);
                (!is_read).then(|| (name.to_owned(), flake.kind, flake.locked.clone()))
            })
            .collect();
        self.read_shelves(moved);
        self.restock();
        self.check_builds();
        self.keep_library();
        self.refresh_library();
    }

    fn read_shelves(&mut self, moved: Vec<(String, FlakeKind, LockedRef)>) {
        let Some(shelves) = self.repositories.shelves.clone() else {
            return;
        };
        if moved.is_empty() {
            return;
        }
        let mut wanted = Vec::with_capacity(moved.len());
        for (name, kind, locked) in moved {
            let mut guard = CancelGuard::default();
            let cancel = guard.renew();
            let reading = Reading::Underway {
                locked: locked.clone(),
                guard,
            };
            self.repositories.readings.insert(name.clone(), reading);
            wanted.push(Wanted {
                name,
                kind,
                locked,
                cancel,
            });
        }
        let sender = self.sender.clone();
        spawn_blocking(
            move || {
                for wanted in wanted {
                    let read = shelves.open(wanted.kind, &wanted.locked, &wanted.cancel);
                    sender
                        .send(move |manager: &mut Manager| {
                            manager.shelf_read(&wanted.name, wanted.locked, read);
                        })
                        .ok();
                }
            },
            |_: &mut Manager, ()| skip_view(),
        );
    }

    fn shelf_read(&mut self, name: &str, locked: LockedRef, read: nix_sources::Result<Shelf>) {
        let awaited = self.repositories.readings.get(name).is_some_and(|reading| {
            matches!(reading, Reading::Underway { locked: awaited, .. } if *awaited == locked)
        });
        let reading = match read {
            Ok(shelf) if awaited => Reading::Ready(Arc::new(shelf)),
            Err(error) if awaited && !matches!(error, Error::Cancelled) => Reading::Failed {
                locked,
                reason: error.to_string(),
            },
            _ => {
                skip_view();
                return;
            }
        };
        motion::reshape();
        self.repositories.readings.insert(name.to_owned(), reading);
        self.restock();
    }

    pub(crate) fn retry_repository(&mut self, name: &str) {
        motion::reshape();
        self.repositories.readings.remove(name);
        self.sources_moved();
    }

    fn refresh_library(&mut self) {
        if self.repositories.refreshed || self.modules.is_none() {
            return;
        }
        let (Some(library), Some(shelves)) =
            (&self.repositories.library, &self.repositories.shelves)
        else {
            return;
        };
        self.repositories.refreshed = true;
        let now = rikka_types::unix_seconds();
        let sources = self.plan.sources();

        let kept: Vec<LockedRef> = library
            .known()
            .values()
            .map(|known| known.locked.clone())
            .collect();
        let old: Vec<(String, Known)> = library
            .known()
            .iter()
            .filter(|(name, known)| {
                !sources.is_used(name) && known.checked.saturating_add(REFRESHED_EVERY) < now
            })
            .map(|(name, known)| (name.clone(), known.clone()))
            .collect();
        let shelves = shelves.clone();
        let sender = self.sender.clone();
        let cancel = self.repositories.refreshing.renew();
        spawn_blocking(
            move || {
                shelves.keep_only(&kept);
                for (name, known) in old {
                    match shelves.newest(known.kind, &known.reference, &cancel) {
                        Ok(shelf) => {
                            sender
                                .send(move |manager: &mut Manager| {
                                    manager.shelf_refreshed(&name, shelf, now);
                                })
                                .ok();
                        }
                        Err(Error::Cancelled) => return,
                        Err(error) => tracing::info!(%error, name, "keeping the known revision"),
                    }
                }
            },
            |_: &mut Manager, ()| skip_view(),
        );
    }

    fn shelf_refreshed(&mut self, name: &str, shelf: Shelf, now: u64) {
        let sources = self.plan.sources_mut();
        let is_idle = sources.flake(name).is_some_and(Flake::is_idle) && !sources.is_used(name);
        if !is_idle {
            skip_view();
            return;
        }
        let is_newer = sources
            .flake(name)
            .is_some_and(|flake| flake.locked != shelf.locked);
        if is_newer {
            motion::reshape();
            sources.relock(name, shelf.locked.clone());
            self.repositories
                .readings
                .insert(name.to_owned(), Reading::Ready(Arc::new(shelf)));
            self.restock();
        } else {
            skip_view();
        }
        if let Some(library) = &mut self.repositories.library {
            library.follow(self.plan.sources(), now);
            library.looked_up(name, now);
            self.save_library();
        }
    }

    pub(super) fn keep_library(&mut self) {
        let sources = self.plan.sources();
        if let Some(library) = &mut self.repositories.library
            && library.follow(sources, rikka_types::unix_seconds())
        {
            self.save_library();
        }
    }

    fn save_library(&mut self) {
        if self.repositories.saving {
            self.repositories.unsaved = true;
            return;
        }
        let Some(library) = self.repositories.library.clone() else {
            return;
        };
        self.repositories.saving = true;
        spawn_blocking(
            move || library.save(),
            |manager: &mut Manager, saved: nix_sources::Result<()>| {
                manager.repositories.saving = false;
                if let Err(error) = saved {
                    tracing::warn!(%error, "failed to save the added repositories");
                    if matches!(manager.repositories.adding, Adding::Idle) {
                        motion::reshape();
                        manager.repositories.adding = Adding::Failed(error.to_string());
                    }
                } else {
                    skip_view();
                }
                if std::mem::take(&mut manager.repositories.unsaved) {
                    manager.save_library();
                }
            },
        );
    }
}
