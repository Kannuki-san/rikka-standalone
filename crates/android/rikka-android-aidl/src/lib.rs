//! Reads the interfaces of Android's services and writes the Rust code to
//! answer and to call them.

mod error;
mod generate;
mod lexer;
mod model;
mod names;
mod parser;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub use error::{Error, Result};

/// Interfaces, and the types they mention.
#[derive(Debug, Default)]
pub struct Definitions {
    files: Vec<model::File>,
}

impl Definitions {
    /// Reads all `.aidl` files of a folder and those in it.
    pub fn read(folder: &Path) -> Result<Self> {
        let mut definitions = Self::default();
        definitions.read_folder(folder)?;
        Ok(definitions)
    }

    fn read_folder(&mut self, folder: &Path) -> Result<()> {
        let failed = |error| Error::Read(folder.to_owned(), error);
        let mut paths = fs::read_dir(folder)
            .map_err(failed)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(failed)?;
        paths.sort();
        for path in paths {
            if path.is_dir() {
                self.read_folder(&path)?;
            } else if path
                .extension()
                .is_some_and(|extension| extension == "aidl")
            {
                let text =
                    fs::read_to_string(&path).map_err(|error| Error::Read(path.clone(), error))?;
                self.add(&text)
                    .map_err(|error| Error::File(path, Box::new(error)))?;
            }
        }
        Ok(())
    }

    /// Adds the text of a file.
    pub fn add(&mut self, text: &str) -> Result<()> {
        self.files.push(parser::parse(text)?);
        Ok(())
    }

    /// The Rust code of all interfaces, structures and enumerations, in modules
    /// named after their packages.
    ///
    /// `known` has the Rust types of parcelables that are written by hand. A
    /// method that mentions any other gets its parcel as it is.
    #[must_use]
    pub fn generate(&self, known: &BTreeMap<&str, &str>) -> String {
        generate::generate(&self.files, known)
    }
}
