use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::SystemTime;

use rikka_file_format::Writer;
use rikka_sync::Mutex;
use zstd::zstd_safe::CParameter;

use crate::append::{append, rewrite};
use crate::index::{Entry, FORMAT, Index, Record};
use crate::key::digest;
use crate::unused::forget_unused;
use crate::used::Used;
use crate::{Error, ShaderKey};

const MOST_STORED: u64 = 8 << 30;
const LONGEST_BINARY: u32 = 64 << 20;

/// The shaders of one program a driver has compiled.
#[derive(Debug)]
pub struct ShaderCache {
    binaries: File,
    index: Mutex<Index>,
    records: Option<Mutex<File>>,
    used: Used,
}

fn open_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    options.open(path)
}

fn file_name(program: &str) -> String {
    let is_plain = |letter: char| letter.is_alphanumeric() || matches!(letter, '-' | '_' | ' ');
    let letters = program.chars();
    letters
        .map(|letter| if is_plain(letter) { letter } else { '_' })
        .collect::<String>()
        .to_lowercase()
}

impl ShaderCache {
    /// Opens the shaders of `program` below `folder`.
    ///
    /// `driver` says everything a binary depends on besides its code.
    pub fn open(folder: &Path, driver: &[u8], program: &str) -> Result<Self, Error> {
        let name = digest(driver).map(|byte| format!("{byte:02x}")).concat();
        let of_driver = folder.join(name);
        std::fs::create_dir_all(&of_driver)?;
        let path = of_driver.join(file_name(program));
        let mut records = open_file(&path.with_added_extension("index"))?;
        let binaries = open_file(&path.with_added_extension("binaries"))?;
        let used = open_file(&folder.join(file_name(program)).with_added_extension("used"))?;
        let now = SystemTime::now();
        let used = Used::open(used, now)?;
        let is_writer = records.try_lock().is_ok();
        let mut bytes = Vec::new();
        records.read_to_end(&mut bytes)?;
        let known = Index::read(&bytes, binaries.metadata()?.len());
        let usable = known.ok().filter(|index| index.end < MOST_STORED);
        if is_writer {
            records.set_modified(now)?;
            binaries.set_modified(now)?;
            write_index(&mut records, usable.as_ref())?;
            binaries.set_len(usable.as_ref().map_or(0, |index| index.end))?;
            forget_unused(folder, now);
        }
        Ok(Self {
            binaries,
            index: Mutex::new(usable.unwrap_or_default()),
            records: is_writer.then(|| Mutex::new(records)),
            used,
        })
    }

    /// Remembers that the program drew with a shader.
    pub fn mark_used(&self, key: ShaderKey) {
        if let Err(error) = self.used.insert(key) {
            tracing::debug!("failed to remember used shader: {error}");
        }
    }

    /// Whether the program drew with a shader, in this or an earlier run.
    pub fn was_used(&self, key: ShaderKey) -> bool {
        self.used.contains(key)
    }

    pub fn contains(&self, key: ShaderKey) -> bool {
        self.index.lock().entries.contains_key(&key)
    }

    /// The binary kept for `key`, unless it is damaged.
    pub fn find(&self, key: ShaderKey) -> Option<Vec<u8>> {
        let entry = *self.index.lock().entries.get(&key)?;
        let found = self.read(entry);
        if let Err(error) = &found {
            tracing::warn!("failed to read kept shader: {error}");
            self.forget(key);
        }
        found.ok()
    }

    /// Forgets the binary kept for `key`, so that a new one can be kept.
    pub fn forget(&self, key: ShaderKey) {
        self.index.lock().entries.remove(&key);
    }

    fn read(&self, entry: Entry) -> io::Result<Vec<u8>> {
        if entry.len > LONGEST_BINARY {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut stored = vec![0; entry.stored_len as usize];
        self.binaries.read_exact_at(&mut stored, entry.at)?;
        let binary = zstd::bulk::decompress(&stored, entry.len as usize)?;
        if binary.len() != entry.len as usize {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(binary)
    }

    /// Keeps `binary` and says whether [`find`](Self::find) has it from now on.
    pub fn keep(&self, key: ShaderKey, binary: &[u8]) -> bool {
        let Some(records) = &self.records else {
            return false;
        };
        if self.contains(key) {
            return true;
        }
        let kept = compress(binary).and_then(|stored| self.write(records, key, binary, &stored));
        kept.inspect_err(|error| tracing::warn!("failed to keep shader: {error}"))
            .unwrap_or(false)
    }

    fn write(
        &self,
        records: &Mutex<File>,
        key: ShaderKey,
        binary: &[u8],
        stored: &[u8],
    ) -> io::Result<bool> {
        let mut records = records.lock();
        let entry = Entry {
            at: self.index.lock().end,
            stored_len: stored.len() as u32,
            len: binary.len() as u32,
        };
        if entry.end() > MOST_STORED || entry.len > LONGEST_BINARY {
            return Ok(false);
        }
        self.binaries.write_all_at(stored, entry.at)?;
        let mut bytes = Vec::new();
        Writer::new(&mut bytes).put(&Record { key, entry });
        append(&mut records, &bytes)?;
        self.index.lock().insert(key, entry);
        Ok(true)
    }
}

fn write_index(records: &mut File, index: Option<&Index>) -> io::Result<()> {
    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    FORMAT.write_header(&mut out);
    let entries = index.iter().flat_map(|index| &index.entries);
    for (key, entry) in entries {
        out.put(&Record {
            key: *key,
            entry: *entry,
        });
    }
    rewrite(records, &bytes)
}

fn compress(binary: &[u8]) -> io::Result<Vec<u8>> {
    const FASTEST: i32 = 1;
    let mut compressor = zstd::bulk::Compressor::new(FASTEST)?;
    compressor.set_parameter(CParameter::ChecksumFlag(true))?;
    compressor.compress(binary)
}
