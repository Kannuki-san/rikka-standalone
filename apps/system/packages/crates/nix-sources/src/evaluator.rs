use std::collections::BTreeMap;

use nixpkgs_search::{Cancel, nix};
use rikka_nix::{FlakeKind, FlakeMetadata, FlakeRef, LockedRef};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};
use crate::outline::Switch;

const OUTLINE: &str = include_str!("nix/outline.nix");
const PACKAGES: &str = include_str!("nix/packages.nix");
const KERNELS: &str = include_str!("nix/kernels.nix");
const MODULES: &str = include_str!("nix/modules.nix");
const CHECK: &str = include_str!("nix/check.nix");
const CHECK_KERNEL: &str = include_str!("nix/check-kernel.nix");

const BATCH: usize = 500;
const MOST_BROKEN: usize = 64;

const EVERYTHING: &[&str] = &[];
const WITHOUT_PEOPLE: &[&str] = &["maintainers"];
const BRIEFLY: &[&str] = &[
    "homepage",
    "license",
    "longDescription",
    "mainProgram",
    "maintainers",
    "platforms",
    "position",
    "unfree",
];

const NO_FLAKE: &str = "flake.nix";
const MISSING: &str = "HTTP error 404";

/// Something a repository offers that can be built before it is chosen for good.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Buildable {
    Package(String),
    /// A kernel, with the driver the system takes from its package set.
    Kernel {
        attribute: String,
        driver: Option<String>,
    },
}

impl Buildable {
    #[must_use]
    pub fn attribute(&self) -> &str {
        match self {
            Self::Package(attribute) | Self::Kernel { attribute, .. } => attribute,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Names {
    pub(crate) packages: Vec<String>,
    pub(crate) kernels: Vec<String>,
    pub(crate) modules: Vec<String>,
    pub(crate) caches: Vec<String>,
    pub(crate) keys: Vec<String>,
}

pub(crate) struct Evaluator<'a> {
    system: &'a str,
    cancel: &'a Cancel,
}

pub(crate) type Found<T> = BTreeMap<String, T>;

impl<'a> Evaluator<'a> {
    pub(crate) fn new(system: &'a str, cancel: &'a Cancel) -> Self {
        Self { system, cancel }
    }

    pub(crate) fn metadata(&self, reference: &FlakeRef) -> Result<FlakeMetadata> {
        let answered = nix::run(
            &[
                "flake",
                "metadata",
                "--json",
                "--no-write-lock-file",
                reference.as_str(),
            ],
            self.cancel,
        );
        let answered = match answered {
            Err(nixpkgs_search::Error::Failed(reason)) => {
                return Err(unreachable(reference, reason));
            }
            answered => answered?,
        };
        Ok(FlakeMetadata::read(&answered).map_err(rikka_nix::Error::from)?)
    }

    pub(crate) fn names(&self, locked: &LockedRef) -> Result<Names> {
        self.apply(OUTLINE, &nix::quoted(locked.as_str()))
    }

    pub(crate) fn packages(
        &self,
        locked: &LockedRef,
        names: &[String],
    ) -> Result<Found<serde_json::Value>> {
        let locked = nix::quoted(locked.as_str());
        let read = |omitted: &[&str], names: &[String]| {
            let (omitted, names) = (nix::list(omitted), nix::list(names));
            self.apply(PACKAGES, &format!("{locked} {omitted} {names}"))
        };
        settle(names, &|names| {
            let found = read(EVERYTHING, names).or_else(|error| {
                failure(error)?;
                read(WITHOUT_PEOPLE, names)
            });
            match names {
                [_] => found.or_else(|error| {
                    failure(error)?;
                    read(BRIEFLY, names)
                }),
                _ => found,
            }
        })
    }

    pub(crate) fn kernels(&self, locked: &LockedRef, names: &[String]) -> Result<Found<String>> {
        self.settled(KERNELS, locked, names)
    }

    pub(crate) fn modules(
        &self,
        locked: &LockedRef,
        names: &[String],
    ) -> Result<Found<Vec<Switch>>> {
        self.settled(MODULES, locked, names)
    }

    pub(crate) fn check(
        &self,
        kind: FlakeKind,
        locked: &LockedRef,
        buildable: &Buildable,
    ) -> Result<()> {
        let locked = nix::quoted(locked.as_str());
        let attribute = nix::quoted(buildable.attribute());
        match buildable {
            Buildable::Package(_) => {
                let from_nur = kind == FlakeKind::Nur;
                self.apply::<String>(CHECK, &format!("{locked} {from_nur} {attribute}"))?;
            }
            Buildable::Kernel { driver, .. } => {
                let driver = nix::list(driver.as_slice());
                self.apply::<Vec<String>>(CHECK_KERNEL, &format!("{locked} {attribute} {driver}"))?;
            }
        }
        Ok(())
    }

    fn settled<T: DeserializeOwned>(
        &self,
        function: &str,
        locked: &LockedRef,
        names: &[String],
    ) -> Result<Found<T>> {
        let locked = nix::quoted(locked.as_str());
        settle(names, &|names| {
            self.apply(function, &format!("{locked} {}", nix::list(names)))
        })
    }

    fn apply<T: DeserializeOwned>(&self, function: &str, arguments: &str) -> Result<T> {
        let answered = nix::run(
            &[
                "eval",
                &nix::installable(self.system),
                "--json",
                "--apply",
                &format!("pkgs: ({function}) pkgs {arguments}"),
            ],
            self.cancel,
        )?;
        Ok(serde_json::from_slice(&answered)?)
    }
}

fn settle<T>(
    names: &[String],
    evaluate: &dyn Fn(&[String]) -> Result<Found<T>>,
) -> Result<Found<T>> {
    let mut found = Found::new();
    let mut broken = 0;
    let mut waiting: Vec<&[String]> = names.chunks(BATCH).rev().collect();
    while let Some(names) = waiting.pop() {
        let reason = match evaluate(names) {
            Ok(settled) => {
                found.extend(settled);
                continue;
            }
            Err(error) => failure(error)?,
        };
        match names {
            [_] if broken == MOST_BROKEN => {
                return Err(nixpkgs_search::Error::Failed(reason).into());
            }
            [name] => {
                broken += 1;
                tracing::info!(name, reason, "leaving out what does not evaluate");
            }
            _ => {
                let (first, second) = names.split_at(names.len() / 2);
                waiting.extend([second, first]);
            }
        }
    }
    Ok(found)
}

fn failure(error: Error) -> Result<String> {
    match error {
        Error::Search(nixpkgs_search::Error::Failed(reason)) => Ok(reason),
        error => Err(error),
    }
}

fn unreachable(reference: &FlakeRef, reason: String) -> Error {
    let named = reference.to_string();
    if reason.contains(NO_FLAKE) {
        return Error::NotAFlake(named);
    }
    match reason.contains(MISSING) {
        true => Error::NotFound(named),
        false => nixpkgs_search::Error::Failed(reason).into(),
    }
}
