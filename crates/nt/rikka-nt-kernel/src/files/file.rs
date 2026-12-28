use std::os::fd::{AsFd, AsRawFd as _, BorrowedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_journal::reason as change;
use rikka_nt_shared::{Carried, Descriptor, Mutex};
use rustix::fs::FileType;
use rustix::io::Errno;

use super::attributes::{Attributes, flag};
use super::entries;
use super::listing::Listing;
use super::sharing::Opened;
use super::streams::Stream;
use crate::access::Mapping;
use crate::devices::Device;
use crate::io::{Completion, Watch};
use crate::session::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileKind {
    Data,
    Directory,
    Pipe,
    Terminal,
    Null,
}

#[derive(Debug)]
pub(crate) struct Disk {
    file: Descriptor,
    path: Mutex<PathBuf>,
    kind: FileKind,
    opened: Option<Opened>,
    pub(crate) listing: Mutex<Option<Listing>>,
    pub(crate) watch: Mutex<Option<Arc<Watch>>>,
    deletes_on_close: Mutex<bool>,
    is_impatient: AtomicBool,
    goes_by_path: AtomicBool,
    stream: Option<Stream>,
    changes: AtomicU32,
}

#[derive(Debug)]
enum Body {
    Disk(Disk),
    Device(Arc<dyn Device>),
}

#[derive(Debug)]
pub(crate) struct File {
    body: Body,
    pub(crate) access: u32,
    pub(crate) options: u32,
    pub(crate) position: AtomicU64,
    pub(crate) completion: Arc<Completion>,
    handle_count: AtomicU32,
    pub(crate) known_to_filters: AtomicU64,
}

impl File {
    pub(crate) fn new(
        file: impl Into<Descriptor>,
        path: PathBuf,
        access: u32,
        options: u32,
    ) -> Self {
        Self::on_disk(Disk::new(file, path, None), access, options)
    }

    pub(crate) fn on_disk(disk: Disk, access: u32, options: u32) -> Self {
        Self::with(Body::Disk(disk), access, options)
    }

    pub(crate) fn on_device(device: Arc<dyn Device>, access: u32, options: u32) -> Self {
        Self::with(Body::Device(device), access, options)
    }

    fn with(body: Body, access: u32, options: u32) -> Self {
        Self {
            body,
            access: Mapping::FILE.granted(access),
            options,
            position: AtomicU64::new(0),
            completion: Arc::default(),
            handle_count: AtomicU32::new(0),
            known_to_filters: AtomicU64::new(0),
        }
    }

    pub(crate) fn disk(&self) -> Result<&Disk, NtStatus> {
        match &self.body {
            Body::Disk(disk) => Ok(disk),
            Body::Device(_) => Err(NtStatus::INVALID_DEVICE_REQUEST),
        }
    }

    pub(crate) fn carried(&self) -> Option<Carried> {
        self.disk().ok().map(|disk| disk.file.carried())
    }

    pub(crate) fn device(&self) -> Option<&Arc<dyn Device>> {
        match &self.body {
            Body::Disk(_) => None,
            Body::Device(device) => Some(device),
        }
    }

    pub(crate) fn is_synchronous(&self) -> bool {
        const SYNCHRONOUS: u32 = 0x10 | 0x20;
        self.options & SYNCHRONOUS != 0
    }

    pub(crate) fn add_handle(&self) {
        self.handle_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn remove_handle(&self) {
        if self.handle_count.fetch_sub(1, Ordering::AcqRel) != 1 {
            return;
        }
        if let Body::Device(device) = &self.body {
            device.close();
        }
        self.completion.cancel(|_| true);
        let known = self.known_to_filters.swap(0, Ordering::AcqRel);
        if known != 0 {
            crate::drivers::file_closed(known);
        }
    }
}

impl Disk {
    pub(crate) fn new(file: impl Into<Descriptor>, path: PathBuf, opened: Option<Opened>) -> Self {
        let file = file.into();
        let kind = match rustix::fs::fstat(&file).map(|stat| FileType::from_raw_mode(stat.st_mode))
        {
            Ok(FileType::Directory) => FileKind::Directory,
            Ok(FileType::Fifo | FileType::Socket) => FileKind::Pipe,
            Ok(FileType::CharacterDevice) if rustix::termios::isatty(&file) => FileKind::Terminal,
            Ok(FileType::CharacterDevice) => FileKind::Null,
            _ => FileKind::Data,
        };
        Self::with(file, path, kind, opened, None)
    }

    pub(super) fn of_link(file: impl Into<Descriptor>, path: PathBuf, is_directory: bool) -> Self {
        let kind = if is_directory {
            FileKind::Directory
        } else {
            FileKind::Data
        };
        let link = Self::with(file.into(), path, kind, None, None);
        link.became_link();
        link
    }

    pub(super) fn of_stream(memory: impl Into<Descriptor>, path: PathBuf, stream: Stream) -> Self {
        Self::with(memory.into(), path, FileKind::Data, None, Some(stream))
    }

    fn with(
        file: Descriptor,
        path: PathBuf,
        kind: FileKind,
        opened: Option<Opened>,
        stream: Option<Stream>,
    ) -> Self {
        Self {
            file,
            path: Mutex::new(path),
            kind,
            opened,
            listing: Mutex::default(),
            watch: Mutex::default(),
            deletes_on_close: Mutex::default(),
            is_impatient: AtomicBool::new(false),
            goes_by_path: AtomicBool::new(false),
            stream,
            changes: AtomicU32::new(0),
        }
    }

    pub(crate) fn is_link(&self) -> bool {
        self.goes_by_path.load(Ordering::Relaxed)
    }

    pub(crate) fn became_link(&self) {
        self.goes_by_path.store(true, Ordering::Relaxed);
    }

    pub(crate) fn is_stream(&self) -> bool {
        self.stream.is_some()
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.path.lock().clone()
    }

    pub(crate) fn real_path(&self) -> PathBuf {
        let path = self.path();
        if self.is_link() || self.is_stream() {
            return path;
        }
        let place = format!("/proc/self/fd/{}", self.file.as_fd().as_raw_fd());
        let layers = Session::current().volume.layers();
        let root = layers.top();
        std::fs::read_link(place)
            .ok()
            .map(|real| layers.known_as(real))
            .filter(|real| real.starts_with(root) || !path.starts_with(root))
            .filter(|real| layers.exists(real))
            .unwrap_or(path)
    }

    pub(crate) fn set_path(&self, path: PathBuf) {
        *self.path.lock() = path;
    }

    pub(crate) fn kind(&self) -> FileKind {
        self.kind
    }

    pub(crate) fn is_seekable(&self) -> bool {
        self.kind == FileKind::Data
    }

    pub(crate) fn opened(&self) -> Option<&Opened> {
        self.opened.as_ref()
    }

    pub(crate) fn attributes(&self) -> Result<Attributes, NtStatus> {
        let path = self.path.lock();
        if self.is_link() {
            return Attributes::of_path(&path);
        }
        let attributes = Attributes::of_file(&self.file, &path)?;
        let Some(stream) = &self.stream else {
            return Ok(attributes);
        };
        let owner = Attributes::of_file(stream.owner(), &path)?;
        Ok(Attributes {
            len: attributes.len,
            allocated: attributes.allocated,
            flags: owner.flags & !flag::DIRECTORY,
            ..owner
        })
    }

    pub(crate) fn note_change(&self, reason: u32) {
        if !self.is_seekable() && self.kind != FileKind::Directory {
            return;
        }
        let before = self.changes.fetch_or(reason, Ordering::Relaxed);
        if before & reason != reason {
            let journal = &Session::current().change_journal;
            journal.note_path(&self.path(), before | reason);
        }
    }

    pub(super) fn is_impatient(&self) -> bool {
        self.is_impatient.load(Ordering::Relaxed)
    }

    pub(super) fn set_impatient(&self, is_impatient: bool) {
        self.is_impatient.store(is_impatient, Ordering::Relaxed);
    }

    pub(crate) fn delete_on_close(&self, deletes: bool) {
        *self.deletes_on_close.lock() = deletes;
    }

    pub(crate) fn is_deleted_on_close(&self) -> bool {
        *self.deletes_on_close.lock()
    }
}

impl AsFd for Disk {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let is_leaving = self.is_deleted_on_close();
        if let Some(stream) = &self.stream {
            let done = if is_leaving {
                stream.delete()
            } else {
                stream.store(&self.file)
            };
            if let Err(status) = done {
                tracing::warn!(%status, "failed to keep stream of file");
            }
            return;
        }
        if !is_leaving {
            let changes = *self.changes.get_mut();
            if changes != 0 {
                let journal = &Session::current().change_journal;
                journal.note_path(&self.path(), changes | change::CLOSE);
            }
            return;
        }
        let path = self.path();
        let removed = if self.kind == FileKind::Directory {
            entries::remove_folder(&path).or_else(|error| match error {
                Errno::NOTDIR => entries::remove_file(&path),
                error => Err(error),
            })
        } else {
            entries::remove_file(&path)
        };
        if let Err(error) = removed {
            tracing::debug!(path = %path.display(), "failed to delete file: {error}");
        }
    }
}
