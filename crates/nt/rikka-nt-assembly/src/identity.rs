use std::fmt;
use std::str::FromStr;

use rikka_xml::Element;

use crate::{Error, Result};

/// The four parts of an assembly's version, major first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u16; 4]);

impl Version {
    /// Whether this version can stand in for `wanted`: only the build and
    /// revision may be higher.
    pub fn satisfies(self, wanted: Self) -> bool {
        self.0[..2] == wanted.0[..2] && self >= wanted
    }
}

impl FromStr for Version {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let invalid = || Error::Version(text.to_owned());
        let mut parts = [0; 4];
        let mut given = text.split('.');
        for part in &mut parts {
            *part = match given.next() {
                Some(number) => number.trim().parse().map_err(|_| invalid())?,
                None => 0,
            };
        }
        match given.next() {
            None => Ok(Self(parts)),
            Some(_) => Err(invalid()),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, build, revision] = self.0;
        write!(formatter, "{major}.{minor}.{build}.{revision}")
    }
}

/// What tells an assembly from others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub version: Version,
    /// `amd64`, `x86`, or `*` for that of the program.
    pub architecture: Option<String>,
    pub public_key_token: Option<String>,
    pub language: Option<String>,
    pub kind: Option<String>,
}

impl Identity {
    /// The assembly that brings what programs without wishes of their own have
    /// always found.
    #[must_use]
    pub fn system_compatible() -> Self {
        Self {
            name: "Microsoft.Windows.SystemCompatible".to_owned(),
            version: Version([6, 0, 0, 0]),
            public_key_token: Some("6595b64144ccf1df".to_owned()),
            ..Self::default()
        }
    }

    pub(crate) fn read(element: &Element<'_>) -> Result<Self> {
        let attribute = |name: &str| element.attribute(name).map(str::to_owned);
        Ok(Self {
            name: attribute("name").ok_or(Error::NoName)?,
            version: element
                .attribute("version")
                .map(Version::from_str)
                .transpose()?
                .unwrap_or_default(),
            architecture: attribute("processorArchitecture"),
            public_key_token: attribute("publicKeyToken"),
            language: attribute("language"),
            kind: attribute("type"),
        })
    }
}

impl fmt::Display for Identity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)?;
        for (name, value) in [
            ("processorArchitecture", &self.architecture),
            ("publicKeyToken", &self.public_key_token),
            ("language", &self.language),
            ("type", &self.kind),
        ] {
            if let Some(value) = value {
                write!(formatter, ",{name}=\"{value}\"")?;
            }
        }
        write!(formatter, ",version=\"{}\"", self.version)
    }
}
