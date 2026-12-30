use std::fs;
use std::path::Path;

use rikka_android_binder::Writer;
use rikka_xml::Element;

use crate::{Error, Result};

const FILE: &str = "system/etc/permissions/platform.xml";
const SPLIT: &str = "split-permission";
const NEW: &str = "new-permission";
const NAME: &str = "name";
const TARGET: &str = "targetSdk";
const FLAG: &str = "featureFlag";
const LATER: i32 = 10_001;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SplitPermission {
    name: String,
    added: Vec<String>,
    target_sdk: i32,
}

impl SplitPermission {
    fn read(element: &Element<'_>) -> Option<Self> {
        let named = |element: &Element<'_>| element.attribute(NAME).map(str::to_owned);
        let target = element.attribute(TARGET);
        Some(Self {
            name: named(element)?,
            added: element.children_named(NEW).filter_map(named).collect(),
            target_sdk: target.map_or(Some(LATER), |target| target.parse().ok())?,
        })
    }

    pub(crate) fn load(android: &Path) -> Result<Vec<Self>> {
        let text = fs::read_to_string(android.join(FILE))?;
        let root = rikka_xml::parse(&text).map_err(Error::Permissions)?;
        let split = root.children_named(SPLIT);
        let settled = split.filter(|element| element.attribute(FLAG).is_none());
        Ok(settled.filter_map(Self::read).collect())
    }

    pub(crate) fn write(&self, parcel: &mut Writer) {
        const NO_FLAG: i32 = 0;
        parcel.i32(NO_FLAG);
        parcel.string(&self.name);
        parcel.list(&self.added, |parcel, name| parcel.string(name));
        parcel.i32(self.target_sdk);
    }
}
