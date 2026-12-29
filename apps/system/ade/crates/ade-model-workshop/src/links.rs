use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ade_model_edit::Followed;
use rikka_fs::Stamp;
use rikka_rk3d::{ElementRef, ModelId};

const FOLDER: &str = "links";

#[derive(Clone, Debug)]
struct Link {
    file: PathBuf,
    /// The file as it was last taken over, or nothing when that is not known.
    taken: Option<Stamp>,
}

/// The layered files a model's images come from, which are taken over again when they change.
/// They are kept beside the histories, since a model file tells nothing of other files.
#[derive(Clone, Debug, Default)]
pub(crate) struct Links {
    store: PathBuf,
    held: BTreeMap<String, Link>,
}

impl Links {
    pub(crate) fn open(folder: &Path, model: ModelId) -> Links {
        let store = folder.join(FOLDER).join(format!("{model}.json"));
        let read = fs::read(&store).ok();
        let files: BTreeMap<String, PathBuf> = read
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let held = files
            .into_iter()
            .map(|(image, file)| (image, Link { file, taken: None }))
            .collect();
        Links { store, held }
    }

    pub(crate) fn add(&mut self, followed: Vec<Followed>) {
        if followed.is_empty() {
            return;
        }
        for Followed { image, file, taken } in followed {
            self.held.insert(image.to_string(), Link { file, taken });
        }
        self.write();
    }

    pub(crate) fn files(&self) -> Vec<PathBuf> {
        self.held.values().map(|link| link.file.clone()).collect()
    }

    /// The images whose files changed since they were taken over, with how the files look now.
    pub(crate) fn changed(&self) -> Vec<(ElementRef, PathBuf, Stamp)> {
        self.held
            .iter()
            .filter_map(|(image, link)| {
                let now = Stamp::of(&link.file).ok().flatten()?;
                let is_changed = Some(now) != link.taken;
                is_changed.then_some((image.parse().ok()?, link.file.clone(), now))
            })
            .collect()
    }

    /// The image was read from its file when that looked like `taken`.
    pub(crate) fn took(&mut self, image: &ElementRef, taken: Stamp) {
        if let Some(link) = self.held.get_mut(&image.to_string()) {
            link.taken = Some(taken);
        }
    }

    pub(crate) fn forget(&mut self, image: &ElementRef) {
        if self.held.remove(&image.to_string()).is_some() {
            self.write();
        }
    }

    fn write(&self) {
        let files: BTreeMap<&String, &PathBuf> = self
            .held
            .iter()
            .map(|(image, link)| (image, &link.file))
            .collect();
        let written = self
            .store
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| serde_json::to_vec_pretty(&files).map_err(Into::into))
            .and_then(|bytes| rikka_fs::replace(&self.store, &bytes));
        if let Err(error) = written {
            tracing::warn!(%error, "the files of a model's images are not remembered");
        }
    }
}
