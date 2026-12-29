use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ade_works::{WorkingFile, Works};
use rikka_video_project::{Change, Document, MediaId, Project};

use crate::{Told, words};

/// The open project and its working file.
pub(crate) struct Held {
    pub(crate) name: String,
    pub(crate) document: Document,
    pub(crate) file: WorkingFile,
    /// The file it was opened from, which is never written to.
    pub(crate) source: Option<PathBuf>,
    pub(crate) frame: i64,
}

impl Held {
    pub(crate) fn new(document: Document, file: WorkingFile, source: Option<PathBuf>) -> Held {
        let named = source.as_deref().unwrap_or(file.path());
        let name = named
            .file_stem()
            .unwrap_or(named.as_os_str())
            .to_string_lossy()
            .into_owned();
        Held {
            name,
            document,
            file,
            source,
            frame: 0,
        }
    }

    pub(crate) fn project(&self) -> &Arc<Project> {
        self.document.project()
    }

    pub(crate) fn offline(&self) -> BTreeSet<MediaId> {
        let media = self.project().all_media();
        media
            .filter(|(_, media)| !media.path().is_file())
            .map(|(id, _)| id)
            .collect()
    }

    pub(crate) fn keep(&mut self, works: &Works) -> Option<String> {
        let document = &mut self.document;
        self.file.write(works, |path| {
            rikka_video_project::save(document.project(), path).map_err(words)?;
            document.saved(path.to_owned(), document.revision());
            Ok(())
        })
    }

    /// Reads the working file again when another program wrote to it.
    pub(crate) fn catch_up(&mut self) -> Told<bool> {
        let Some(now) = self.file.changed() else {
            return Ok(false);
        };
        self.document = opened(self.file.path()).map_err(|error| {
            format!(
                "another program changed the working file and it can no longer be read: {error}"
            )
        })?;
        self.file.read_again(now);
        self.frame = self.frame.min(self.project().end());
        Ok(true)
    }
}

pub(crate) fn opened(path: &Path) -> Told<Document> {
    Document::open(path).map_err(|error| format!("{} cannot be opened: {error}", path.display()))
}

pub(crate) fn named(change: &Change) -> String {
    match change {
        Change::Named(name) => name.to_string(),
        Change::Edit(_) => "Changed".to_owned(),
    }
}
