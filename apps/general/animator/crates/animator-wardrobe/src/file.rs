use std::collections::{BTreeMap, BTreeSet};

use animator_track::Tracks;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::fastening::{Closed, FastenerKey};
use crate::outfit::{Outfit, ShownKey};
use rikka_model_core::PartSlot;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShownKeyFile {
    material: String,
    frame: u32,
    shown: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FastenerKeyFile {
    fastener: String,
    frame: u32,
    closed: [f32; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutfitFile {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    hidden: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    slots: BTreeMap<String, PartSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keys: Vec<ShownKeyFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fasteners: Vec<FastenerKeyFile>,
}

impl OutfitFile {
    #[must_use]
    pub fn from_outfit(outfit: &Outfit) -> Self {
        Self {
            hidden: outfit.hidden().map(str::to_owned).collect(),
            slots: outfit
                .assignments()
                .map(|(material, slot)| (material.to_owned(), slot))
                .collect(),
            keys: outfit
                .keys
                .all_keys()
                .map(|key| ShownKeyFile {
                    material: key.material.clone(),
                    frame: key.frame,
                    shown: key.shown,
                })
                .collect(),
            fasteners: outfit
                .fasteners
                .all_keys()
                .map(|key| FastenerKeyFile {
                    fastener: key.fastener.clone(),
                    frame: key.frame,
                    closed: [key.closed.from, key.closed.to],
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hidden.is_empty()
            && self.slots.is_empty()
            && self.keys.is_empty()
            && self.fasteners.is_empty()
    }

    pub fn outfit(self) -> Result<Outfit> {
        if self
            .hidden
            .iter()
            .chain(self.slots.keys())
            .chain(self.keys.iter().map(|key| &key.material))
            .chain(self.fasteners.iter().map(|key| &key.fastener))
            .any(|name| name.trim().is_empty())
        {
            return Err(Error::Unnamed);
        }
        let mut keys = Tracks::default();
        for key in self.keys {
            if let Some(repeated) = keys.insert(ShownKey {
                material: key.material,
                frame: key.frame,
                shown: key.shown,
            }) {
                return Err(Error::Repeated {
                    name: repeated.material,
                    frame: repeated.frame,
                });
            }
        }
        let mut fasteners = Tracks::default();
        for key in self.fasteners {
            let [from, to] = key.closed;
            if let Some(repeated) = fasteners.insert(FastenerKey {
                fastener: key.fastener,
                frame: key.frame,
                closed: Closed::new(from, to),
            }) {
                return Err(Error::Repeated {
                    name: repeated.fastener,
                    frame: repeated.frame,
                });
            }
        }
        Ok(Outfit::new(keys, fasteners, self.hidden, self.slots))
    }
}
