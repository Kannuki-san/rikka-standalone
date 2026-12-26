use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) use rikka_nt_hive::Change;
use rikka_nt_hive::journal::{FIRST_RECORD, LEN_AT, MAGIC, NAME, decode_all, records};
use rikka_nt_shared::Mutex;
use rustix::fs::{FlockOperation, flock};
use rustix::mm::{MapFlags, ProtFlags};

use super::settled;

const MAP_LEN: usize = 4096;

pub(super) fn read(folder: &Path) -> io::Result<Option<Vec<Change>>> {
    let bytes = match std::fs::read(folder.join(NAME)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(Some(decode_all(records(&bytes))))
}

pub(super) fn write(folder: &Path, changes: &[Change]) -> io::Result<()> {
    let records = changes.iter().flat_map(Change::encode).collect::<Vec<_>>();
    let mut contents = MAGIC.to_vec();
    contents.extend((FIRST_RECORD + records.len() as u64).to_le_bytes());
    contents.extend(records);
    contents.resize(contents.len().max(MAP_LEN), 0);
    let fresh = folder.join("registry.journal.new");
    std::fs::write(&fresh, contents)?;
    std::fs::rename(fresh, folder.join(NAME))
}

#[derive(Debug)]
struct Head(*mut u8);

unsafe impl Send for Head {}
unsafe impl Sync for Head {}

impl Head {
    fn len(&self) -> &AtomicU64 {
        unsafe { &*self.0.add(LEN_AT).cast::<AtomicU64>() }
    }
}

impl Drop for Head {
    fn drop(&mut self) {
        let _ = unsafe { rustix::mm::munmap(self.0.cast(), MAP_LEN) };
    }
}

#[derive(Debug)]
pub(super) struct Journal {
    file: File,
    head: Head,
    writing: Mutex<()>,
    seen: Mutex<u64>,
    _presence: File,
}

fn unreadable(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

impl Journal {
    pub(super) fn open(folder: &Path) -> io::Result<Self> {
        let open = |name: &str| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(folder.join(name))
        };
        let presence = open("registry.users")?;
        if flock(&presence, FlockOperation::NonBlockingLockExclusive).is_ok() {
            settled::settle(folder)?;
        }
        flock(&presence, FlockOperation::LockShared)?;
        let file = open(NAME)?;
        let memory = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                MAP_LEN,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &file,
                0,
            )
        }?;
        let journal = Self {
            file,
            head: Head(memory.cast()),
            writing: Mutex::new(()),
            seen: Mutex::new(FIRST_RECORD),
            _presence: presence,
        };
        let mut magic = [0; MAGIC.len()];
        journal.file.read_exact_at(&mut magic, 0)?;
        if magic != MAGIC {
            return Err(unreadable("not a registry journal"));
        }
        Ok(journal)
    }

    pub(super) fn append(&self, change: &Change) -> io::Result<()> {
        let bytes = change.encode();
        let _alone = self.writing.lock();
        flock(&self.file, FlockOperation::LockExclusive)?;
        let end = self.head.len().load(Ordering::Acquire);
        let written = self.file.write_all_at(&bytes, end);
        if written.is_ok() {
            let end = end + bytes.len() as u64;
            self.head.len().store(end, Ordering::Release);
        }
        flock(&self.file, FlockOperation::Unlock)?;
        written?;
        Ok(())
    }

    pub(super) fn follow(&self, mut apply: impl FnMut(Change)) -> io::Result<()> {
        let end = self.head.len().load(Ordering::Acquire);
        let mut seen = self.seen.lock();
        if *seen >= end {
            return Ok(());
        }
        let mut bytes = vec![0; (end - *seen) as usize];
        self.file.read_exact_at(&mut bytes, *seen)?;
        *seen = end;
        for change in decode_all(&bytes) {
            apply(change);
        }
        Ok(())
    }
}
