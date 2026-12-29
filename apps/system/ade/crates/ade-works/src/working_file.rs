use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use rikka_fs::{Stamp, create_unused};

use crate::{Works, names};

/// The file an open document is kept in, and how it stands against the document.
#[derive(Clone, Debug)]
pub struct WorkingFile {
    path: PathBuf,
    /// The file as it was last read or written here. Nothing while the name is only planned.
    seen: Option<Stamp>,
    unwritten: Option<String>,
}

impl WorkingFile {
    /// A file of its own that the first writing makes. `is_taken` claims names no file has yet.
    #[must_use]
    pub fn planned(
        works: &Works,
        stem: &str,
        extension: &str,
        is_taken: impl Fn(&Path) -> bool,
    ) -> WorkingFile {
        let path = names(works.folder(), stem, extension)
            .find(|path| !path.exists() && !is_taken(path))
            .unwrap_or_default();
        WorkingFile {
            path,
            seen: None,
            unwritten: None,
        }
    }

    /// A file that is about to be read.
    #[must_use]
    pub fn found(path: PathBuf) -> WorkingFile {
        WorkingFile {
            seen: stamp(&path),
            path,
            unwritten: None,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file is this document's, rather than a name it will ask for.
    #[must_use]
    pub fn is_written(&self) -> bool {
        self.seen.is_some()
    }

    /// Whether the document is kept in the file at `path`.
    #[must_use]
    pub fn is_at(&self, path: &Path) -> bool {
        self.is_written() && self.path == path
    }

    /// Why the file does not hold the document as it stands, when it does not.
    #[must_use]
    pub fn unwritten(&self) -> Option<&str> {
        self.unwritten.as_deref()
    }

    /// How the file looks now, when another program wrote to it.
    #[must_use]
    pub fn changed(&self) -> Option<Stamp> {
        self.seen?;
        stamp(&self.path).filter(|now| Some(*now) != self.seen)
    }

    /// The file was read again as `stamp` tells it.
    pub fn read_again(&mut self, stamp: Stamp) {
        self.seen = Some(stamp);
        self.unwritten = None;
    }

    /// Writes the document with `write`, and answers what the agent has to hear of it: that the
    /// file does not hold the change, or that it got another name than the planned one.
    pub fn write(
        &mut self,
        works: &Works,
        write: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Option<String> {
        let planned = self.path.clone();
        self.unwritten = self.put(works, write).err();
        match &self.unwritten {
            Some(reason) => Some(format!(
                "The working file does not hold this yet: {reason}."
            )),
            None => (self.path != planned).then(|| {
                format!(
                    "Someone else took {}, so every change is kept in {}.",
                    planned.display(),
                    self.path.display()
                )
            }),
        }
    }

    fn put(
        &mut self,
        works: &Works,
        write: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        works.ready()?;
        let is_new = self.seen.is_none() || !self.path.exists();
        if is_new {
            self.claim()?;
        }
        let written = write(&self.path);
        if is_new && written.is_err() {
            let _ = fs::remove_file(&self.path);
            self.seen = None;
        }
        written?;
        self.seen = stamp(&self.path);
        Ok(())
    }

    /// Takes a name with an empty file, since conversations work in one folder at a time.
    fn claim(&mut self) -> Result<(), String> {
        let folder = self.path.parent().unwrap_or(Path::new(""));
        let stem = part(self.path.file_stem());
        let extension = part(self.path.extension());
        let (path, _) = create_unused(names(folder, &stem, &extension))
            .map_err(|error| format!("failed to make {}: {error}", self.path.display()))?;
        self.path = path;
        Ok(())
    }
}

fn part(name: Option<&OsStr>) -> String {
    name.unwrap_or_default().to_string_lossy().into_owned()
}

fn stamp(path: &Path) -> Option<Stamp> {
    Stamp::of(path).ok().flatten()
}
