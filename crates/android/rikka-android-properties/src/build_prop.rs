use std::collections::BTreeMap;

use crate::{Area, Result};

const READ_ONLY: &str = "ro.";
const SOURCES: [&str; 5] = ["product", "odm", "vendor", "system_ext", "system"];
const PRODUCT_PARTS: [&str; 5] = ["brand", "device", "manufacturer", "model", "name"];

/// Properties by name, as the `build.prop` files of the partitions and
/// whoever starts the system give them.
#[derive(Clone, Debug, Default)]
pub struct Properties {
    values: BTreeMap<String, String>,
}

impl Properties {
    /// Adds the lines of a `build.prop` file. As in Android, the first value of
    /// a read-only property stays and all others are replaced.
    pub fn read(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            match name.strip_suffix('?') {
                Some(name) => self.set_default(name.trim(), value.trim()),
                None if name.starts_with(READ_ONLY) => self.set_default(name.trim(), value.trim()),
                None => self.set(name.trim(), value.trim()),
            }
        }
    }

    /// Sets a property, whatever it was before.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.values.insert(name.into(), value.into());
    }

    /// Sets a property nobody has set yet.
    pub fn set_default(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.values
            .entry(name.into())
            .or_insert_with(|| value.into());
    }

    /// The value of a property.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Fills in the properties `init` derives from those of the partitions: what
    /// the product is called, its fingerprint and the processors it runs code
    /// of.
    pub fn derive(&mut self) {
        for part in PRODUCT_PARTS {
            let found = SOURCES
                .iter()
                .find_map(|source| self.get(&format!("ro.product.{source}.{part}")));
            if let Some(value) = found.map(str::to_owned) {
                self.set_default(format!("ro.product.{part}"), value);
            }
        }
        let parts = [
            "ro.product.brand",
            "ro.product.name",
            "ro.product.device",
            "ro.build.version.release_or_codename",
            "ro.build.id",
            "ro.build.version.incremental",
            "ro.build.type",
            "ro.build.tags",
        ]
        .map(|name| self.get(name).unwrap_or("unknown"));
        let [brand, name, device, release, id, incremental, kind, tags] = parts;
        let fingerprint =
            format!("{brand}/{name}/{device}:{release}/{id}/{incremental}:{kind}/{tags}");
        self.set_default("ro.build.fingerprint", fingerprint);
        for list in ["abilist", "abilist32", "abilist64"] {
            let found = SOURCES
                .iter()
                .find_map(|source| self.get(&format!("ro.{source}.product.cpu.{list}")));
            if let Some(value) = found.map(str::to_owned) {
                self.set_default(format!("ro.product.cpu.{list}"), value);
            }
        }
    }

    /// Writes all properties into an area.
    pub fn store(&self, area: &mut Area) -> Result<()> {
        self.values
            .iter()
            .try_for_each(|(name, value)| area.set(name, value))
    }
}
