use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::Stream;
use rikka_mounts::MountWatcher;
use rikka_ui::DragOffer;
use shell_kit::StateFile;

use crate::album::Album;
use crate::item::Item;
use crate::keeper::Keeper;
use crate::offered::{self, Picture};

const PICTURES: &str = "stash";

const THREAD: &str = "rikka-stash";

#[derive(Clone)]
pub struct Stash {
    keeper: Keeper,
    album: Option<Arc<Album>>,
    _mounts: Arc<Option<MountWatcher>>,
}

impl Stash {
    #[must_use]
    pub fn open(file: Option<StateFile>) -> Stash {
        let album = file
            .as_ref()
            .map(|file| Arc::new(Album::new(file.path().with_file_name(PICTURES))));
        let keeper = Keeper::new(file);
        let following = keeper.clone();
        let mounts = MountWatcher::start(move || following.drives_changed())
            .inspect_err(|error| tracing::warn!("cannot follow drives of the stash: {error}"))
            .ok();
        let stash = Stash {
            keeper,
            album,
            _mounts: Arc::new(mounts),
        };
        let loading = stash.clone();
        let loader = std::thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || loading.load());
        if let Err(error) = loader {
            tracing::warn!("failed to load stashed files: {error}");
        }
        stash
    }

    #[must_use]
    pub fn items(&self) -> Arc<[Item]> {
        self.keeper.shown().get()
    }

    pub fn changes(&self) -> impl Stream<Item = Arc<[Item]>> + Send + 'static {
        self.keeper.shown().changes()
    }

    #[must_use]
    pub fn take_in(&self, offer: &DragOffer, unnamed: &str) -> bool {
        let mut files = offered::files(offer);
        if files.is_empty() {
            files.extend(self.save_picture(offer, unnamed));
        }
        !files.is_empty() && self.keeper.add(files)
    }

    pub fn release(&self, taken: &[Arc<Path>]) {
        self.keeper.remove(taken);
        if let Some(album) = &self.album {
            taken.iter().for_each(|path| album.leave(path));
        }
    }

    pub fn discard(&self, unwanted: &Arc<Path>) {
        self.keeper.remove(std::slice::from_ref(unwanted));
        if let Some(album) = &self.album {
            album.discard(unwanted);
        }
    }

    pub fn clear(&self) {
        let cleared = self.keeper.clear();
        if let Some(album) = &self.album {
            cleared.iter().for_each(|path| album.discard(path));
        }
    }

    fn save_picture(&self, offer: &DragOffer, unnamed: &str) -> Option<PathBuf> {
        let album = self.album.as_ref()?;
        let picture = Picture::read(offer, unnamed)?;
        album
            .save(&picture)
            .inspect_err(|error| tracing::warn!("failed to stash picture: {error}"))
            .ok()
    }

    fn load(&self) {
        let held = self.keeper.load();
        if let Some(album) = &self.album {
            album.sweep(|path| held.iter().any(|held| held == path));
        }
    }
}

impl std::fmt::Debug for Stash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stash")
            .field("items", &self.items())
            .finish_non_exhaustive()
    }
}
