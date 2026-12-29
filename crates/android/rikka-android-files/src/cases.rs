use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use rikka_sync::Mutex;

const MOST_FOLDERS: usize = 32;

type Stamp = [i64; 4];

#[derive(Debug)]
struct Names {
    stamp: Stamp,
    by_lowercase: HashMap<String, OsString>,
}

#[derive(Debug, Default)]
pub(crate) struct Cases(Mutex<HashMap<PathBuf, Names>>);

fn stamp(folder: &Path) -> Option<Stamp> {
    let about = fs::metadata(folder).ok()?;
    Some([
        about.mtime(),
        about.mtime_nsec(),
        about.ctime(),
        about.ctime_nsec(),
    ])
}

impl Names {
    fn read(folder: &Path, stamp: Stamp) -> Option<Self> {
        let entries = fs::read_dir(folder).ok()?.flatten();
        let names = entries.map(|entry| entry.file_name());
        let by_lowercase = names.filter_map(|name| Some((name.to_str()?.to_lowercase(), name)));
        Some(Self {
            stamp,
            by_lowercase: by_lowercase.collect(),
        })
    }
}

impl Cases {
    pub(crate) fn find(&self, folder: &Path, name: &OsStr) -> Option<OsString> {
        let wanted = name.to_str()?.to_lowercase();
        let stamp = stamp(folder)?;
        let mut known = self.0.lock();
        if known.get(folder).is_none_or(|names| names.stamp != stamp) {
            if known.len() >= MOST_FOLDERS {
                known.clear();
            }
            known.insert(folder.to_owned(), Names::read(folder, stamp)?);
        }
        known.get(folder)?.by_lowercase.get(&wanted).cloned()
    }

    pub(crate) fn add(&self, folder: &Path, name: &OsStr) {
        let mut known = self.0.lock();
        let (Some(names), Some(stamp)) = (known.get_mut(folder), stamp(folder)) else {
            return;
        };
        if let Some(text) = name.to_str() {
            names
                .by_lowercase
                .insert(text.to_lowercase(), name.to_owned());
        }
        names.stamp = stamp;
    }
}
