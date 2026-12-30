use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

const SCHEMES: [&str; 5] = [
    "github:",
    "gitlab:",
    "sourcehut:",
    "git+https://",
    "https://",
];

const PINS: [&str; 2] = ["narHash=", "rev="];

/// The address of a flake on the network, as `nix` spells it.
///
/// Only schemes that name a public server are taken, so a reference never
/// reads a file of this machine.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FlakeRef(String);

impl FlakeRef {
    pub fn parse(text: &str) -> Result<Self> {
        let named = SCHEMES
            .iter()
            .find_map(|scheme| text.strip_prefix(scheme))
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'));
        let plain = text
            .chars()
            .all(|ch| ch.is_ascii_graphic() && !matches!(ch, '"' | '\\' | '#' | '<' | '>' | '`'));
        match named && plain {
            true => Ok(Self(text.to_owned())),
            false => Err(Error::FlakeRef(text.to_owned())),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether both name the same repository; the servers ignore letter case.
    #[must_use]
    pub fn is_same_repository(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl fmt::Display for FlakeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for FlakeRef {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        Self::parse(&text)
    }
}

impl From<FlakeRef> for String {
    fn from(reference: FlakeRef) -> Self {
        reference.0
    }
}

/// A flake reference that names one exact revision, which pure evaluation accepts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LockedRef(FlakeRef);

impl LockedRef {
    pub fn parse(text: &str) -> Result<Self> {
        let reference = FlakeRef::parse(text)?;
        let pinned = text.split_once('?').is_some_and(|(_, query)| {
            query
                .split('&')
                .any(|field| PINS.iter().any(|pin| field.starts_with(pin)))
        });
        match pinned {
            true => Ok(Self(reference)),
            false => Err(Error::Unlocked(text.to_owned())),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl From<LockedRef> for FlakeRef {
    fn from(locked: LockedRef) -> Self {
        locked.0
    }
}

impl fmt::Display for LockedRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<String> for LockedRef {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        Self::parse(&text)
    }
}

impl From<LockedRef> for String {
    fn from(locked: LockedRef) -> Self {
        locked.0.into()
    }
}

/// What `nix flake metadata --json` says about the newest revision of a flake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlakeMetadata {
    pub locked: LockedRef,
    pub description: String,
    pub last_modified: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    url: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    last_modified: Option<i64>,
}

impl FlakeMetadata {
    pub fn read(json: &[u8]) -> Result<Self> {
        let answer: Answer = serde_json::from_slice(json).map_err(Error::Metadata)?;
        Ok(Self {
            locked: LockedRef::parse(&answer.url)?,
            description: answer.description.unwrap_or_default(),
            last_modified: answer.last_modified,
        })
    }
}
