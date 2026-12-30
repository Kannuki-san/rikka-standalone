use std::collections::{BTreeMap, BTreeSet};

use rikka_nix::Caches;
use serde::{Deserialize, Serialize};

use crate::key;

const DEFAULT: &str = "default";
const ENABLE: &str = ".enable";
const SCOPES: [&str; 2] = ["programs.", "services."];
const OWN_CACHE: &str = "https://cache.nixos.org";
const WHETHER: &str = "Whether to enable ";

/// What a repository offers besides its packages.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outline {
    pub description: String,
    pub last_modified: Option<i64>,
    pub features: Vec<Feature>,
    pub kernels: Vec<Kernel>,
    pub caches: Caches,
}

/// Something a repository adds to the whole system: a NixOS module, with the
/// option that switches it on when it has one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feature {
    pub module: String,
    pub option: Option<String>,
    pub about: String,
}

/// A kernel package set the system can boot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kernel {
    pub attribute: String,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Switch {
    option: String,
    about: String,
}

impl Feature {
    /// What the feature is called: its option without the parts every option
    /// shares, or the module's name.
    #[must_use]
    pub fn title(&self) -> &str {
        let Some(option) = &self.option else {
            return &self.module;
        };
        let base = base(option);
        SCOPES
            .iter()
            .find_map(|scope| base.strip_prefix(scope))
            .unwrap_or(base)
    }
}

pub(crate) fn features(modules: BTreeMap<String, Vec<Switch>>) -> Vec<Feature> {
    let alone = modules.len() == 1;
    let mut plain = Vec::new();
    let mut switched: BTreeMap<String, (usize, bool, Feature)> = BTreeMap::new();
    for (module, switches) in modules {
        if switches.is_empty() {
            if alone || module != DEFAULT {
                plain.push(Feature {
                    module,
                    option: None,
                    about: String::new(),
                });
            }
            continue;
        }
        let bases: BTreeSet<String> = switches
            .iter()
            .map(|switch| format!("{}.", base(&switch.option)))
            .collect();
        let whole: Vec<Switch> = switches
            .into_iter()
            .filter(|switch| {
                let own = format!("{}.", base(&switch.option));
                !bases
                    .iter()
                    .any(|other| *other != own && own.starts_with(other))
            })
            .collect();
        let (size, general) = (whole.len(), module == DEFAULT);
        for switch in whole {
            let option = switch.option.clone();
            let narrower = switched
                .get(&switch.option)
                .is_none_or(|(least, was_general, _)| (size, general) < (*least, *was_general));
            if !narrower {
                continue;
            }
            let mut feature = Feature {
                module: module.clone(),
                option: Some(switch.option),
                about: readable(&switch.about),
            };
            if feature.about == feature.title() {
                feature.about.clear();
            }
            switched.insert(option, (size, general, feature));
        }
    }
    let mut features: Vec<Feature> = switched
        .into_values()
        .map(|(_, _, feature)| feature)
        .collect();
    features.extend(plain);
    features
}

pub(crate) fn caches(addresses: Vec<String>, keys: Vec<String>) -> Caches {
    let mut caches: Caches = addresses
        .into_iter()
        .map(|address| address.trim_end_matches('/').to_owned())
        .filter(|address| address.starts_with("https://") && address != OWN_CACHE)
        .map(|address| (address, BTreeSet::new()))
        .collect();
    let mut strays = BTreeSet::new();
    for signing in keys.into_iter().filter(|word| key::is_public_key(word)) {
        let host = format!("https://{}", key::host_of(&signing));
        let owner = caches
            .iter_mut()
            .find(|(address, _)| address.as_str() == host);
        match owner {
            Some((_, owned)) => {
                owned.insert(signing);
            }
            None if host == OWN_CACHE => {}
            None => {
                strays.insert(signing);
            }
        }
    }
    for owned in caches.values_mut().filter(|owned| owned.is_empty()) {
        owned.clone_from(&strays);
    }
    caches.retain(|_, owned| !owned.is_empty());
    caches
}

fn base(option: &str) -> &str {
    option.strip_suffix(ENABLE).unwrap_or(option)
}

fn readable(about: &str) -> String {
    let joined = about.split_whitespace().collect::<Vec<&str>>().join(" ");
    let named = joined.strip_prefix(WHETHER).unwrap_or(&joined);
    named.trim_end_matches(['.', ' ']).to_owned()
}
