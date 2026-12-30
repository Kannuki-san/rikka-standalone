use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::duties::duties;
use crate::{Duty, Error, Manifest, Package, Resources, Result, Selection, Signer};

const PROCESSORS: [&str; 6] = [
    "arm64-v8a",
    "armeabi",
    "armeabi-v7a",
    "riscv64",
    "x86",
    "x86_64",
];
const CONFIGURATION: &str = "config.";

/// All package files that make up an app: its base, and splits that add to it.
#[derive(Debug)]
pub struct AppFiles {
    packages: Vec<Package>,
    manifest: Manifest,
    resources: Resources,
}

fn processor_of(split: &str) -> Option<&'static str> {
    let at = split.rfind(CONFIGURATION)?;
    let name = split[at + CONFIGURATION.len()..].replace('_', "-");
    let known = PROCESSORS
        .iter()
        .find(|known| known.replace('_', "-") == name);
    known.copied()
}

impl AppFiles {
    /// Opens the files of an app for a device. Splits for other processors than
    /// the first one of `processors` that the app is for are left out.
    pub fn open(files: &[PathBuf], selection: &Selection, processors: &[&str]) -> Result<Self> {
        let mut packages = files
            .iter()
            .map(|file| Package::open(file, selection))
            .collect::<Result<Vec<_>>>()?;
        let base = packages
            .iter()
            .position(|package| package.manifest().split.is_none())
            .ok_or(Error::Missing("base"))?;
        packages.swap(0, base);
        let (first, splits) = packages.split_first().ok_or(Error::Missing("base"))?;
        let is_same = |split: &Package| {
            split.manifest().package == first.manifest().package
                && split.manifest().version_code == first.manifest().version_code
        };
        if !splits.iter().all(is_same) {
            return Err(Error::Mixed);
        }
        let known: BTreeSet<_> = packages.iter().flat_map(Package::processors).collect();
        let chosen = processors.iter().find(|name| known.contains(**name));
        packages.retain(|package| {
            let split = package.manifest().split.as_deref().and_then(processor_of);
            split.is_none_or(|processor| Some(&processor) == chosen)
        });

        let mut manifest = packages[0].manifest().clone();
        let mut resources = packages[0].resources().clone();
        for split in &packages[1..] {
            manifest.add(split.manifest());
            resources.add(split.resources());
        }
        Ok(Self {
            packages,
            manifest,
            resources,
        })
    }

    /// What the app says about itself, with what its splits add.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    #[must_use]
    pub fn resources(&self) -> &Resources {
        &self.resources
    }

    /// The files that are used, with the names of the splits.
    pub fn files(&self) -> impl Iterator<Item = (Option<&str>, &Path)> {
        self.packages
            .iter()
            .map(|package| (package.manifest().split.as_deref(), package.path()))
    }

    /// Checks all files, and tells who signed them.
    pub fn verify(&self) -> Result<Vec<Signer>> {
        let signers = self.packages[0].verify()?;
        for split in &self.packages[1..] {
            let others = split.verify()?;
            let are_same = others.len() == signers.len()
                && others
                    .iter()
                    .zip(&signers)
                    .all(|(other, signer)| other.certificate == signer.certificate);
            if !are_same {
                return Err(Error::Mixed);
            }
        }
        Ok(signers)
    }

    /// Who signed the app, for one whose files were checked before.
    pub fn signers(&self) -> Result<Vec<Signer>> {
        self.packages[0].signers()
    }

    /// The kinds of processors the app has libraries for.
    #[must_use]
    pub fn processors(&self) -> BTreeSet<String> {
        self.packages.iter().flat_map(Package::processors).collect()
    }

    /// What its services do for all apps.
    pub fn duties(&mut self, selection: &Selection) -> Result<Vec<Duty>> {
        let packages = &mut self.packages;
        duties(&self.manifest, &self.resources, selection, |name| {
            read(packages, name)
        })
    }

    /// Writes the libraries for a kind of processor into a folder.
    pub fn extract_libraries(&mut self, processor: &str, folder: &Path) -> Result<()> {
        for package in &mut self.packages {
            for name in package.libraries(processor) {
                let bytes = package.read(&format!("lib/{processor}/{name}"))?;
                fs::write(folder.join(&name), bytes.unwrap_or_default())?;
            }
        }
        Ok(())
    }
}

fn read(packages: &mut [Package], name: &str) -> Result<Option<Vec<u8>>> {
    for package in packages {
        if let Some(bytes) = package.read(name)? {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}
