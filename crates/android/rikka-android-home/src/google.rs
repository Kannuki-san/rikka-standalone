use std::fs;
use std::path::{Path, PathBuf};

use rikka_net::{CancelToken, Checksum, Flow, Overwrite, blocking};
use serde::Deserialize;

use crate::error::{At as _, Error, Result};

const NEWEST: &str = "https://api.github.com/repos/microg/GmsCore/releases/latest";
const FORMAT: &str = "application/vnd.github+json";
const DIGEST: &str = "sha256:";

/// A release of microG, free software that stands in for Google's services on
/// which many apps rely.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoogleServices {
    pub version: String,
    files: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

fn is_file_of(name: &str, package: &str) -> bool {
    let rest = name
        .strip_prefix(package)
        .and_then(|rest| rest.strip_prefix('-'));
    let number = rest.and_then(|rest| rest.strip_suffix(".apk"));
    number.is_some_and(|number| number.bytes().all(|digit| digit.is_ascii_digit()))
}

impl GoogleServices {
    /// The packages it consists of, the one with the services first.
    pub const PACKAGES: [&'static str; 2] = ["com.google.android.gms", "com.android.vending"];

    /// Asks for the newest release.
    pub fn newest() -> Result<Self> {
        let release = blocking::Client::default()
            .get(NEWEST)
            .header("accept", FORMAT)
            .send()
            .and_then(|answer| answer.error_for_status())
            .and_then(|answer| answer.bytes())
            .map_err(Error::Download)?;
        Self::read(&release)
    }

    /// Understands how GitHub describes a release.
    pub fn read(release: &[u8]) -> Result<Self> {
        let release: Release = serde_json::from_slice(release).map_err(Error::Described)?;
        let files = Self::PACKAGES.map(|package| {
            let mut assets = release.assets.iter();
            let found = assets.find(|asset| is_file_of(&asset.name, package));
            found.cloned().ok_or(Error::Incomplete(package))
        });
        Ok(Self {
            version: release.tag_name.trim_start_matches('v').to_owned(),
            files: files.into_iter().collect::<Result<_>>()?,
        })
    }

    /// How much is downloaded.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    /// Whether an app with its services is of this release.
    #[must_use]
    pub fn is_installed(&self, version: Option<&str>) -> bool {
        version.is_some_and(|version| version.trim_start_matches('v').starts_with(&self.version))
    }

    /// Downloads its packages into a folder, and tells of the share that is
    /// there.
    pub fn download(
        &self,
        folder: &Path,
        cancel: &CancelToken,
        on_progress: impl Fn(f32) + Clone + Send + 'static,
    ) -> Result<Vec<PathBuf>> {
        fs::create_dir_all(folder).at(folder)?;
        let total = self.bytes().max(1) as f32;
        let mut before = 0;
        let mut files = Vec::new();
        for file in &self.files {
            let path = folder.join(&file.name);
            let digest = file
                .digest
                .as_deref()
                .and_then(|digest| digest.strip_prefix(DIGEST));
            let digest = digest.ok_or(Error::Unverifiable)?;
            let (told, start) = (on_progress.clone(), before);
            let transfer = blocking::Client::default()
                .download(file.browser_download_url.as_str(), &path)
                .checksum(Checksum::sha256(digest).map_err(Error::Download)?)
                .overwrite(Overwrite::Replace)
                .cancel_token(cancel.clone())
                .on_progress(move |progress| {
                    told((start + progress.transferred) as f32 / total);
                    Flow::Continue
                })
                .spawn();
            transfer
                .join()
                .map_err(|error| match cancel.is_cancelled() {
                    true => Error::Cancelled,
                    false => Error::Download(error),
                })?;
            before += file.size;
            files.push(path);
        }
        Ok(files)
    }
}
