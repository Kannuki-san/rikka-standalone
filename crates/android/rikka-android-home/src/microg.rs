use serde::Deserialize;

use crate::error::{Error, Result};
use crate::google::{Asset, Package};
use crate::{Edition, GoogleServices};

pub(crate) const NEWEST: &str = "https://api.github.com/repos/microg/GmsCore/releases/latest";
const DIGEST: &str = "sha256:";

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<File>,
}

#[derive(Debug, Deserialize)]
struct File {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

impl File {
    fn is_of(&self, package: &str) -> bool {
        let rest = self
            .name
            .strip_prefix(package)
            .and_then(|rest| rest.strip_prefix('-'));
        let number = rest.and_then(|rest| rest.strip_suffix(".apk"));
        number.is_some_and(|number| number.bytes().all(|digit| digit.is_ascii_digit()))
    }

    fn asset(&self) -> Result<Asset> {
        let digest = self.digest.as_deref();
        let digest = digest.and_then(|digest| digest.strip_prefix(DIGEST));
        Ok(Asset {
            name: self.name.clone(),
            url: self.browser_download_url.clone(),
            bytes: self.size,
            sha256: digest.ok_or(Error::Untrusted)?.to_owned(),
        })
    }
}

impl GoogleServices {
    /// Understands how GitHub describes a release of microG.
    pub fn read_release(release: &[u8]) -> Result<Self> {
        let release: Release = serde_json::from_slice(release).map_err(Error::Described)?;
        let find = |name| {
            let mut files = release.assets.iter();
            let file = files.find(|file| file.is_of(name));
            let files = vec![file.ok_or(Error::NotOffered(name))?.asset()?];
            Ok(Package { name, files })
        };
        let packages = [Self::SERVICES, Self::STORE].into_iter().map(find);
        Ok(Self {
            edition: Edition::MicroG,
            version: release.tag_name.trim_start_matches('v').to_owned(),
            packages: packages.collect::<Result<_>>()?,
        })
    }
}
