use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_file_format::JsonFormat;
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};

use crate::error::{At, Result};

const FORMAT: JsonFormat = JsonFormat::new("rikka-windows-run");
const EXTENSION: &str = "json";

/// What a run is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    /// A program that is listed.
    Program(String),
    /// A component to install, by its identifier.
    Component(String),
    /// Anything else the person started.
    Other,
    Startup,
    Prepare,
}

/// A run for as long as it lasts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    pub purpose: Purpose,
    pub title: String,
    /// The process that watches over it.
    pub supervisor: u32,
    pub started: i64,
    pub log: PathBuf,
}

/// All runs, each in a file whoever watches over it has
/// locked.
#[derive(Clone, Debug)]
pub struct Runs {
    folder: PathBuf,
}

#[derive(Debug)]
pub(crate) struct Registration {
    path: PathBuf,
    _lock: File,
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path) {
            tracing::debug!(path = %self.path.display(), %error, "failed to remove run");
        }
    }
}

fn read_live(path: &Path) -> Option<RunRecord> {
    let file = File::open(path).ok()?;
    if flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok() {
        let _ = fs::remove_file(path);
        return None;
    }
    FORMAT.load(path).ok()
}

impl Runs {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    /// Changes whenever a run begins or ends.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn register(&self, record: &RunRecord) -> Result<Registration> {
        fs::create_dir_all(&self.folder).at(&self.folder)?;
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let RunRecord {
            supervisor,
            started,
            ..
        } = record;
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("{started}-{supervisor}-{number}.{EXTENSION}");
        let path = self.folder.join(&name);
        let hidden = self.folder.join(format!(".{name}"));
        let mut lock = File::create(&hidden).at(&hidden)?;
        flock(&lock, FlockOperation::LockExclusive).at(&hidden)?;
        lock.write_all(FORMAT.encode(record)?.as_bytes())
            .at(&hidden)?;
        fs::rename(&hidden, &path).at(&path)?;
        Ok(Registration { path, _lock: lock })
    }

    /// All runs, the oldest first.
    #[must_use]
    pub fn list(&self) -> Vec<RunRecord> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let is_record = |path: &PathBuf| {
            let is_hidden = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'));
            !is_hidden && path.extension().is_some_and(|kind| kind == EXTENSION)
        };
        let mut records: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(is_record)
            .filter_map(|path| read_live(&path))
            .collect();
        records.sort_by_key(|record| record.started);
        records
    }
}
