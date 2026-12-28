use std::fs;
use std::path::PathBuf;

use rikka_dirs::Paths;

use crate::Outcome;

const ANDROID_VARIABLE: &str = "RIKKA_ANDROID_ROOT";

/// The folders of the person that Android lives in.
#[derive(Debug)]
pub(crate) struct Place {
    pub(crate) android: PathBuf,
    pub(crate) data: PathBuf,
    pub(crate) root: PathBuf,
}

impl Place {
    pub(crate) fn find(paths: &Paths) -> Outcome<Self> {
        let home = paths.data_dir().join("android");
        let place = Self {
            android: std::env::var_os(ANDROID_VARIABLE)
                .map_or_else(|| home.join("system"), PathBuf::from),
            data: home.join("data"),
            root: paths
                .runtime_dir()
                .unwrap_or(paths.cache_dir())
                .join("android"),
        };
        for folder in [&place.data, &place.root] {
            fs::create_dir_all(folder)?;
        }
        Ok(place)
    }
}
