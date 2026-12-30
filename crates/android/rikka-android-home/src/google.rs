use std::fs;
use std::path::{Path, PathBuf};

use rikka_net::{CancelToken, blocking};
use serde::{Deserialize, Serialize};

use crate::download::fetch;
use crate::error::{At as _, Error, Result};
use crate::{catalogue, microg};

const LONGEST_OFFER: usize = 16 << 20;

/// Who makes the services many apps rely on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edition {
    /// Google, with the Play Store.
    Google,
    /// microG, free software that stands in for Google's.
    MicroG,
}

/// The services of Google that many apps rely on, or what stands in for them,
/// as they are downloaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoogleServices {
    pub edition: Edition,
    pub version: String,
    pub(crate) packages: Vec<Package>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Package {
    pub(crate) name: &'static str,
    pub(crate) files: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asset {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

impl GoogleServices {
    /// The package apps ask for the services.
    pub const SERVICES: &'static str = "com.google.android.gms";
    /// The package of the store.
    pub const STORE: &'static str = "com.android.vending";
    /// The package with what Google's own services keep about the device.
    pub const FRAMEWORK: &'static str = "com.google.android.gsf";

    /// Asks for the newest ones.
    pub fn newest(edition: Edition) -> Result<Self> {
        let url = match edition {
            Edition::Google => catalogue::ADDRESS,
            Edition::MicroG => microg::NEWEST,
        };
        let answer = blocking::Client::default()
            .get(url)
            .send()
            .and_then(|answer| answer.error_for_status())
            .and_then(|answer| answer.bytes_limited(LONGEST_OFFER))
            .map_err(Error::Download)?;
        match edition {
            Edition::Google => Self::read_catalogue(&answer, catalogue::KEY),
            Edition::MicroG => Self::read_release(&answer),
        }
    }

    /// How much is downloaded.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        let files = self.packages.iter().flat_map(|package| &package.files);
        files.map(|file| file.bytes).sum()
    }

    /// Whether they are to take the place of an installed version. The Play
    /// Store updates Google's own ones by itself.
    #[must_use]
    pub fn updates(&self, installed: &str) -> bool {
        self.edition == Edition::MicroG
            && !installed.trim_start_matches('v').starts_with(&self.version)
    }

    /// Downloads the files of each package into a folder, in the order they are
    /// to be installed in, and tells of the share that is there.
    pub fn download(
        &self,
        folder: &Path,
        cancel: &CancelToken,
        on_progress: impl Fn(f32) + Clone + Send + 'static,
    ) -> Result<Vec<Vec<PathBuf>>> {
        let total = self.bytes().max(1) as f32;
        let mut before = 0;
        let mut packages = Vec::new();
        for package in &self.packages {
            let folder = folder.join(package.name);
            fs::create_dir_all(&folder).at(&folder)?;
            let mut paths = Vec::new();
            for file in &package.files {
                let path = folder.join(&file.name);
                let (told, start) = (on_progress.clone(), before);
                fetch(&file.url, &path, &file.sha256, cancel, move |progress| {
                    told((start + progress.transferred) as f32 / total);
                })?;
                before += file.bytes;
                paths.push(path);
            }
            packages.push(paths);
        }
        Ok(packages)
    }
}
