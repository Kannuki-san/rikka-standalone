use std::io;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::files::{read_if_exists, remove_if_exists};
use crate::owner::Owner;

#[derive(Debug)]
pub(crate) struct KeptFile {
    path: PathBuf,
    owner: Owner,
    original: Option<String>,
}

impl KeptFile {
    pub(crate) fn open(folder: &Path, name: &str) -> Result<Self> {
        let path = folder.join(name);
        let read = || {
            let owner = Owner::of(folder)?;
            let original = owner.act(|| read_if_exists(&path))?;
            Ok((owner, original))
        };
        match read() {
            Ok((owner, original)) => Ok(Self {
                path,
                owner,
                original,
            }),
            Err(source) => Err(Error::Read {
                path: path.display().to_string(),
                source,
            }),
        }
    }

    pub(crate) fn owner(&self) -> Owner {
        self.owner
    }

    pub(crate) fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }

    pub(crate) fn write(&self, contents: &str) -> Result<()> {
        self.owner
            .act(|| rikka_fs::replace(&self.path, contents))
            .map_err(|source| Error::Write {
                path: self.path.display().to_string(),
                source,
            })
    }

    pub(crate) fn restore(&self) -> io::Result<()> {
        self.owner.act(|| match &self.original {
            Some(contents) => rikka_fs::replace(&self.path, contents),
            None => remove_if_exists(&self.path),
        })
    }
}
