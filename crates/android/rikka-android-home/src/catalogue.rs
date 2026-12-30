use std::collections::BTreeMap;
use std::path::Path;

use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;

use crate::error::{Error, Result};
use crate::google::{Asset, Package};
use crate::{Edition, GoogleServices, Release};

pub(crate) const ADDRESS: &str = "https://apps.grapheneos.org/metadata.1.0.sjson";
pub(crate) const KEY: &str = "RWQtZwEu1br1lMh911L3yPOs97cQb9LOks/ALBbqGl21ul695ocWR/ir";
const PACKAGES: &str = "https://apps.grapheneos.org/packages";
const OLDEST: u64 = 1_797_878_545;

const ALGORITHM: &[u8] = b"Ed";
const KEY_AT: usize = 10;
const STABLE: &str = "stable";
const CONFIGURATION: &str = "config.";
const PROCESSORS: [&str; 2] = ["x86_64", "arm64-v8a"];
const OTHER_PROCESSORS: [&str; 2] = ["armeabi-v7a", "x86"];

#[derive(Debug, Deserialize)]
struct Catalogue {
    time: u64,
    packages: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct Listed {
    variants: BTreeMap<u64, Variant>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Variant {
    version_name: String,
    channel: String,
    #[serde(default)]
    min_sdk: i32,
    #[serde(default = "endless")]
    max_sdk: i32,
    abis: Option<Vec<String>>,
    #[serde(default)]
    static_deps: Vec<String>,
    apks: Vec<String>,
    apk_hashes: Vec<String>,
    apk_sizes: Vec<u64>,
}

fn endless() -> i32 {
    i32::MAX
}

fn verified<'a>(signed: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let signed = signed.strip_suffix(b"\n").unwrap_or(signed);
    let at = signed.iter().rposition(|byte| *byte == b'\n')?;
    let (message, signature) = (&signed[..at], &signed[at + 1..]);
    let (key, signature) = (STANDARD.decode(key).ok()?, STANDARD.decode(signature).ok()?);
    let (named, key) = key.split_at_checked(KEY_AT)?;
    let (by, signature) = signature.split_at_checked(KEY_AT)?;
    if !named.starts_with(ALGORITHM) || named != by {
        return None;
    }
    let is_valid = UnparsedPublicKey::new(&ED25519, key).verify(message, signature);
    is_valid.is_ok().then_some(message)
}

fn is_for_other(file: &str, processor: &str) -> bool {
    let Some(at) = file.rfind(CONFIGURATION) else {
        return false;
    };
    let kind = file[at + CONFIGURATION.len()..].trim_end_matches(".apk");
    let mut known = PROCESSORS.iter().chain(&OTHER_PROCESSORS);
    known.any(|known| *known != processor && known.replace('-', "_") == kind)
}

impl Variant {
    fn is_for(&self, processor: &str) -> bool {
        self.channel == STABLE
            && (self.min_sdk..=self.max_sdk).contains(&Release::SDK)
            && self.static_deps.is_empty()
            && self
                .abis
                .as_ref()
                .is_none_or(|abis| abis.iter().any(|known| known == processor))
    }

    fn assets(&self, package: &str, code: u64, processor: &str) -> Result<Vec<Asset>> {
        let count = self.apks.len();
        if self.apk_hashes.len() != count || self.apk_sizes.len() != count {
            return Err(Error::Untrusted);
        }
        let digests = self.apk_hashes.iter().zip(&self.apk_sizes);
        let files = self.apks.iter().zip(digests);
        files
            .filter(|(name, _)| !is_for_other(name, processor))
            .map(|(name, (sha256, bytes))| {
                if Path::new(name).file_name() != Some(name.as_ref()) {
                    return Err(Error::Untrusted);
                }
                Ok(Asset {
                    name: name.clone(),
                    url: format!("{PACKAGES}/{package}/{code}/{name}"),
                    bytes: *bytes,
                    sha256: sha256.clone(),
                })
            })
            .collect()
    }
}

impl Listed {
    fn newest_for(&self, processor: &str) -> Option<(u64, &Variant)> {
        let mut newest = self.variants.iter().rev();
        let (code, variant) = newest.find(|(_, variant)| variant.is_for(processor))?;
        Some((*code, variant))
    }
}

impl GoogleServices {
    /// Understands the catalogue GrapheneOS lists unchanged packages of Google
    /// in, if it is signed with `key`, a public key as signify writes it.
    pub fn read_catalogue(signed: &[u8], key: &str) -> Result<Self> {
        let message = verified(signed, key).ok_or(Error::Untrusted)?;
        let mut catalogue: Catalogue = serde_json::from_slice(message).map_err(Error::Described)?;
        if catalogue.time < OLDEST {
            return Err(Error::Untrusted);
        }
        let mut find = |name| -> Result<_> {
            let listed = catalogue.packages.remove(name);
            let listed = listed.ok_or(Error::NotOffered(name))?;
            let listed: Listed = serde_json::from_value(listed).map_err(Error::Described)?;
            Ok((name, listed))
        };
        let listed = [
            find(Self::FRAMEWORK)?,
            find(Self::SERVICES)?,
            find(Self::STORE)?,
        ];
        let fitting = PROCESSORS.into_iter().find_map(|processor| {
            let chosen = listed.iter().map(|(name, listed)| {
                let (code, variant) = listed.newest_for(processor)?;
                Some((*name, code, variant))
            });
            Some((processor, chosen.collect::<Option<Vec<_>>>()?))
        });
        let (processor, chosen) = fitting.ok_or(Error::NotOffered(Self::SERVICES))?;
        let services = chosen.iter().find(|(name, ..)| *name == Self::SERVICES);
        let version = services.map(|(_, _, variant)| variant.version_name.clone());
        let packages = chosen.iter().map(|(name, code, variant)| {
            let files = variant.assets(name, *code, processor)?;
            Ok(Package { name, files })
        });
        Ok(Self {
            edition: Edition::Google,
            version: version.unwrap_or_default(),
            packages: packages.collect::<Result<_>>()?,
        })
    }
}
