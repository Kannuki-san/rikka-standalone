//! The folder where the workshops keep what they work on.

mod working_file;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

pub use working_file::WorkingFile;

/// Where the working files of a project are, from its root.
pub const FOLDER: &str = ".rikka/works";

/// Where the code of shaders is kept among the working files.
pub const SHADERS: &str = "shaders";

const IGNORE: &str = ".gitignore";

/// A folder of working files, which version control leaves alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Works {
    folder: PathBuf,
}

impl Works {
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>) -> Works {
        Works {
            folder: folder.into(),
        }
    }

    /// The working files of the project at `root`.
    #[must_use]
    pub fn of(root: &Path) -> Works {
        Works::new(root.join(FOLDER))
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether a file is a working file rather than one of the person's.
    #[must_use]
    pub fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.folder)
    }

    /// Makes the folder if it is not there yet.
    pub fn ready(&self) -> Result<(), String> {
        fs::create_dir_all(&self.folder)
            .and_then(|()| match File::create_new(self.folder.join(IGNORE)) {
                Ok(mut ignore) => io::Write::write_all(&mut ignore, b"*\n"),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
                Err(error) => Err(error),
            })
            .map_err(|error| format!("failed to make {}: {error}", self.folder.display()))
    }

    /// Makes a folder among the working files if it is not there yet.
    pub fn place(&self, name: &str) -> Result<PathBuf, String> {
        self.ready()?;
        let place = self.folder.join(name);
        fs::create_dir_all(&place)
            .map_err(|error| format!("failed to make {}: {error}", place.display()))?;
        Ok(place)
    }

    /// The working files themselves and the shaders beside them, and nothing deeper.
    pub fn files(&self) -> io::Result<Vec<PathBuf>> {
        let mut found = files(&self.folder)?;
        found.retain(|path| path.file_name().is_some_and(|name| name != IGNORE));
        found.extend(files(&self.folder.join(SHADERS))?);
        Ok(found)
    }
}

/// The names a new file may take, best first: `hero.psd`, then `hero 2.psd`.
pub fn names(folder: &Path, stem: &str, extension: &str) -> impl Iterator<Item = PathBuf> {
    let first = folder.join(format!("{stem}.{extension}"));
    let others = (2..).map(move |number| folder.join(format!("{stem} {number}.{extension}")));
    std::iter::once(first).chain(others)
}

fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            found.push(entry.path());
        }
    }
    Ok(found)
}
