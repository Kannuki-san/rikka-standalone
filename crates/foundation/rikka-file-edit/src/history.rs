use rikka_sync::{Mutex, MutexGuard};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::writer::{self, Precondition};

const INDEX: &str = "index.jsonl";

const EXECUTABLE: u32 = 0o755;

#[derive(Clone, Debug)]
pub struct History {
    state: Arc<Mutex<HistoryState>>,
}

/// A file as it was before something changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot<'a> {
    pub bytes: &'a [u8],
    pub executable: bool,
}

#[derive(Debug, Default)]
pub struct RewindReport {
    pub restored: Vec<PathBuf>,
    pub failed: Vec<Error>,
}

#[derive(Debug)]
struct HistoryState {
    folder: PathBuf,
    checkpoint: u64,
    entries: Option<Vec<Entry>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    checkpoint: u64,
    path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    executable: bool,
}

impl History {
    #[must_use]
    pub fn open(folder: impl Into<PathBuf>) -> History {
        History {
            state: Arc::new(Mutex::new(HistoryState {
                folder: folder.into(),
                checkpoint: 0,
                entries: None,
            })),
        }
    }

    pub fn set_checkpoint(&self, checkpoint: u64) {
        self.state().checkpoint = checkpoint;
    }

    #[must_use]
    pub fn checkpoint(&self) -> u64 {
        self.state().checkpoint
    }

    pub fn record(&self, path: &Path, before: Option<&[u8]>) -> Result<()> {
        let before = before.map(|bytes| Snapshot {
            bytes,
            executable: is_executable(path),
        });
        self.record_at(self.checkpoint(), [(path, before)])
    }

    /// Records files something else already changed, as they were `before`, among the changes
    /// made since `checkpoint`. A file recorded there earlier keeps its earlier state.
    pub fn record_at<'a>(
        &self,
        checkpoint: u64,
        changed: impl IntoIterator<Item = (&'a Path, Option<Snapshot<'a>>)>,
    ) -> Result<()> {
        let mut state = self.state();
        let mut known: HashSet<PathBuf> = state
            .entries()?
            .iter()
            .filter(|entry| entry.checkpoint == checkpoint)
            .map(|entry| entry.path.clone())
            .collect();
        let mut fresh = Vec::new();
        for (path, before) in changed {
            if !known.insert(path.to_owned()) {
                continue;
            }
            let stored = before
                .map(|before| state.store_snapshot(before.bytes))
                .transpose()
                .map_err(|error| unrecorded(path, &error))?;
            fresh.push(Entry {
                checkpoint,
                path: path.to_owned(),
                before: stored,
                executable: before.is_some_and(|before| before.executable),
            });
        }
        let Some(first) = fresh.first().map(|entry| entry.path.clone()) else {
            return Ok(());
        };
        state
            .append(fresh)
            .map_err(|error| unrecorded(&first, &error))
    }

    pub fn changed_since(&self, checkpoint: u64) -> Result<Vec<PathBuf>> {
        let mut state = self.state();
        let mut changed = Vec::new();
        for entry in state.entries_since(checkpoint)? {
            if state.read_snapshot(entry.before.as_deref())? != read_current(&entry.path)? {
                changed.push(entry.path);
            }
        }
        Ok(changed)
    }

    pub fn rewind(&self, checkpoint: u64) -> Result<RewindReport> {
        let mut state = self.state();
        let mut report = RewindReport::default();
        let mut unrestored = HashSet::new();
        for entry in state.entries_since(checkpoint)? {
            match state.restore(&entry) {
                Ok(true) => report.restored.push(entry.path),
                Ok(false) => {}
                Err(error) => {
                    report.failed.push(error);
                    unrestored.insert(entry.path);
                }
            }
        }
        state.prune(checkpoint, &unrestored)?;
        Ok(report)
    }

    fn state(&self) -> MutexGuard<'_, HistoryState> {
        self.state.lock()
    }
}

impl HistoryState {
    fn entries(&mut self) -> Result<&mut Vec<Entry>> {
        if self.entries.is_none() {
            self.entries = Some(read_index(&self.folder.join(INDEX))?);
        }
        Ok(self.entries.get_or_insert_default())
    }

    fn entries_since(&mut self, since: u64) -> Result<Vec<Entry>> {
        let mut seen = HashSet::new();
        Ok(self
            .entries()?
            .iter()
            .filter(|entry| entry.checkpoint >= since && seen.insert(entry.path.clone()))
            .cloned()
            .collect())
    }

    fn read_snapshot(&self, before: Option<&str>) -> Result<Option<Vec<u8>>> {
        let Some(name) = before else {
            return Ok(None);
        };
        let path = self.folder.join(name);
        let bytes = std::fs::read(&path).map_err(|error| io(&path, &error))?;
        match sha256_hex(&bytes) == name {
            true => Ok(Some(bytes)),
            false => Err(Error::Io {
                path: path.display().to_string(),
                reason: "the kept copy is damaged".to_owned(),
            }),
        }
    }

    fn restore(&self, entry: &Entry) -> Result<bool> {
        let snapshot = self.read_snapshot(entry.before.as_deref())?;
        if snapshot == read_current(&entry.path)? {
            return Ok(false);
        }
        match snapshot {
            Some(bytes) if entry.executable => {
                writer::write_new_as(&entry.path, &bytes, EXECUTABLE)?;
            }
            Some(bytes) => writer::write(&entry.path, &bytes, &Precondition::Any)?,
            None => remove_if_exists(&entry.path)?,
        }
        Ok(true)
    }

    fn store_snapshot(&self, bytes: &[u8]) -> Result<String> {
        let name = sha256_hex(bytes);
        let path = self.folder.join(&name);
        let is_kept = std::fs::read(&path).is_ok_and(|kept| kept == bytes);
        if !is_kept {
            writer::write_unsynced(&path, bytes)?;
        }
        Ok(name)
    }

    fn append(&mut self, fresh: Vec<Entry>) -> Result<()> {
        let index = self.folder.join(INDEX);
        let mut lines = Vec::new();
        for entry in &fresh {
            serde_json::to_writer(&mut lines, entry).map_err(|error| Error::Io {
                path: index.display().to_string(),
                reason: error.to_string(),
            })?;
            lines.push(b'\n');
        }
        std::fs::create_dir_all(&self.folder).map_err(|error| io(&self.folder, &error))?;
        self.entries()?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&index)
            .map_err(|error| io(&index, &error))?;
        let written = file.write_all(&lines).and_then(|()| file.sync_data());
        if let Err(error) = written {
            self.entries = None;
            return Err(io(&index, &error));
        }
        self.entries()?.extend(fresh);
        Ok(())
    }

    fn prune(&mut self, since: u64, unrestored: &HashSet<PathBuf>) -> Result<()> {
        let folder = self.folder.clone();
        let entries = self.entries()?;
        let (pruned, retained): (Vec<Entry>, Vec<Entry>) = std::mem::take(entries)
            .into_iter()
            .partition(|entry| entry.checkpoint >= since && !unrestored.contains(&entry.path));
        *entries = retained;
        if pruned.is_empty() {
            return Ok(());
        }

        let mut index = Vec::new();
        for entry in entries.iter() {
            serde_json::to_writer(&mut index, entry).map_err(|error| Error::Io {
                path: folder.join(INDEX).display().to_string(),
                reason: error.to_string(),
            })?;
            index.push(b'\n');
        }
        writer::write(&folder.join(INDEX), &index, &Precondition::Any)?;

        let referenced: HashSet<&str> = entries
            .iter()
            .filter_map(|entry| entry.before.as_deref())
            .collect();
        for name in pruned.iter().filter_map(|entry| entry.before.as_deref()) {
            if !referenced.contains(name) {
                remove_if_exists(&folder.join(name))?;
            }
        }
        Ok(())
    }
}

fn read_index(path: &Path) -> Result<Vec<Entry>> {
    let Some(bytes) = read_current(path)? else {
        return Ok(Vec::new());
    };
    let whole = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |end| end + 1);
    if whole < bytes.len() {
        drop_cut_line(path, whole as u64).map_err(|error| io(path, &error))?;
    }
    bytes[..whole]
        .split_inclusive(|byte| *byte == b'\n')
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_slice(line).map_err(|error| Error::Io {
                path: path.display().to_string(),
                reason: format!("line {}: {error}", index + 1),
            })
        })
        .collect()
}

fn drop_cut_line(path: &Path, whole: u64) -> std::io::Result<()> {
    let index = OpenOptions::new().write(true).open(path)?;
    index.set_len(whole)?;
    index.sync_data()
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(io(path, &error)),
        _ => Ok(()),
    }
}

fn read_current(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io(path, &error)),
    }
}

fn unrecorded(path: &Path, error: &Error) -> Error {
    Error::HistoryWrite {
        path: path.display().to_string(),
        reason: error.to_string(),
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|file| file.permissions().mode() & 0o100 != 0)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    false
}

fn sha256_hex(bytes: &[u8]) -> String {
    rikka_types::hex::encode(Sha256::digest(bytes))
}

fn io(path: &Path, error: &std::io::Error) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: error.to_string(),
    }
}
