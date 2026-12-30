use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use rikka_archive::Archive;

use crate::document::Document;
use crate::duties::{Duty, duties};
use crate::manifest::Manifest;
use crate::resources::{Resources, Selection};
use crate::signature::{Signer, signers};
use crate::{Error, Result, jar};

const MANIFEST: &str = "AndroidManifest.xml";
const RESOURCES: &str = "resources.arsc";
const NEEDS_WHOLE_SIGNATURE: i32 = 30;
const LIBRARIES: &str = "lib/";

/// A package file, whose signature nobody has checked yet.
#[derive(Debug)]
pub struct Package {
    path: PathBuf,
    archive: Archive,
    resources: Resources,
    manifest: Manifest,
    sdk: u16,
}

impl Package {
    /// Opens a package and reads its manifest for a device.
    pub fn open(path: &Path, selection: &Selection) -> Result<Self> {
        let mut archive = Archive::open(path)?;
        let manifest = read(&mut archive, MANIFEST)?.ok_or(Error::Missing("manifest"))?;
        let resources = match read(&mut archive, RESOURCES)? {
            Some(bytes) => Resources::read(&bytes)?,
            None => Resources::default(),
        };
        let manifest = Manifest::read(&Document::read(&manifest)?, &resources, selection)?;
        Ok(Self {
            path: path.to_owned(),
            archive,
            resources,
            manifest,
            sdk: selection.sdk,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn resources(&self) -> &Resources {
        &self.resources
    }

    /// What its services do for all apps.
    pub fn duties(&mut self, selection: &Selection) -> Result<Vec<Duty>> {
        let archive = &mut self.archive;
        duties(&self.manifest, &self.resources, selection, |name| {
            read(archive, name)
        })
    }

    /// Checks the whole file, and tells who signed it.
    pub fn verify(&self) -> Result<Vec<Signer>> {
        self.signed_by(false)
    }

    /// Who signed the package, for one that comes from a trusted place.
    pub fn signers(&self) -> Result<Vec<Signer>> {
        self.signed_by(true)
    }

    fn signed_by(&self, is_trusted: bool) -> Result<Vec<Signer>> {
        let is_old = self.manifest.application.target_sdk < NEEDS_WHOLE_SIGNATURE;
        match signers(&mut File::open(&self.path)?, self.sdk.into(), is_trusted) {
            Err(Error::Unsigned) if is_old => {
                jar::signers(&mut Archive::open(&self.path)?, is_trusted)
            }
            signers => signers,
        }
    }

    /// The bytes of a file in the package.
    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        read(&mut self.archive, name)
    }

    /// The kinds of processors the package has libraries for.
    pub fn processors(&self) -> BTreeSet<String> {
        let names = self.archive.entries().iter().map(|entry| entry.name());
        names
            .filter_map(|name| name.strip_prefix(LIBRARIES)?.split_once('/'))
            .map(|(processor, _)| processor.to_owned())
            .collect()
    }

    /// The names of the libraries for a kind of processor.
    pub fn libraries(&self, processor: &str) -> Vec<String> {
        let folder = format!("{LIBRARIES}{processor}/");
        let names = self.archive.entries().iter().map(|entry| entry.name());
        names
            .filter_map(|name| name.strip_prefix(&folder))
            .filter(|name| !name.is_empty() && !name.contains('/'))
            .map(str::to_owned)
            .collect()
    }
}

pub(crate) fn read(archive: &mut Archive, name: &str) -> Result<Option<Vec<u8>>> {
    let index = archive
        .entries()
        .iter()
        .position(|entry| entry.name() == name);
    index
        .map(|index| archive.read_entry(index))
        .transpose()
        .map_err(Error::from)
}
