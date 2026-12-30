use std::fs;
use std::path::Path;
use std::sync::{Arc, Weak};

use rikka_android_keystore::{Build, Owner, Platform};
use rikka_android_properties::Properties;

use crate::{Error, Result, System};

const PROPERTIES: &str = "system/build.prop";
const VERSION: &str = "ro.build.version.release";
const PATCH: &str = "ro.build.version.security_patch";
const VERSION_STEP: i32 = 10_000;
const PATCH_STEP: i32 = 100;

#[derive(Debug)]
pub(crate) struct KeyOwners {
    system: Weak<System>,
    build: Build,
}

fn build(android: &Path) -> Result<Build> {
    let mut properties = Properties::default();
    properties.read(&fs::read_to_string(android.join(PROPERTIES))?);
    let numbers = |name| -> Option<Vec<i32>> {
        let parts = properties.get(name)?.split(['-', '.']);
        parts.map(|part| part.parse().ok()).collect()
    };
    let version = numbers(VERSION).and_then(|parts| parts.first().copied());
    let patch = numbers(PATCH).and_then(|parts| Some((*parts.first()?, *parts.get(1)?)));
    let ((year, month), version) = patch.zip(version).ok_or(Error::Unversioned)?;
    Ok(Build {
        version: version * VERSION_STEP,
        patch_level: year * PATCH_STEP + month,
    })
}

impl KeyOwners {
    pub(crate) fn new(system: &Arc<System>) -> Result<Self> {
        Ok(Self {
            system: Arc::downgrade(system),
            build: build(&system.place.android)?,
        })
    }
}

impl Platform for KeyOwners {
    fn build(&self) -> Build {
        self.build
    }

    fn owners(&self, user: u32) -> Vec<Owner> {
        let Some(system) = self.system.upgrade() else {
            return Vec::new();
        };
        let packages = system.packages.lock();
        let owners = packages.of_user(user).map(|app| Owner {
            package: app.name().to_owned(),
            version: app.manifest.version_code,
            certificates: app.own_certificates(),
        });
        owners.collect()
    }
}
