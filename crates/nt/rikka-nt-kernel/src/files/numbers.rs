use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rikka_nt_shared::{Mutex, Private};

#[derive(Debug, Default)]
pub(crate) struct KnownNumbers(Mutex<HashMap<u64, PathBuf>>);

impl KnownNumbers {
    pub(crate) fn note(&self, number: u64, path: &Path) {
        const MOST: usize = 0x4000;
        let _shared = Private::leave();
        let mut known = self.0.lock();
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(number, path.to_owned());
    }

    pub(crate) fn find(&self, number: u64) -> Option<PathBuf> {
        self.0.lock().get(&number).cloned()
    }
}
