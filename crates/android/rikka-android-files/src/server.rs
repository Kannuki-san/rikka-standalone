use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{self, IoSlice, Read as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{FileExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use bytemuck::{Pod, bytes_of, pod_read_unaligned};
use rikka_sync::Mutex;

use crate::cases::Cases;
use crate::folders::{Folders, c_path, owner, set_owner};
use crate::nodes::Nodes;
use crate::protocol::{
    Access, Allocate, Attributes, AttributesOut, Create, Entry, FolderEntry, Forget, ForgetOne,
    ForgetSome, HEADER_LEN, Incoming, InitIn, InitOut, LARGEST_WRITE, MINOR_VERSION, MakeFolder,
    MakeNode, Open, Opened, Outgoing, PAGES, Read, Release, Rename, RenameWithFlags, Seek,
    SetAttributes, Sought, Space, Sync, VERSION, Write, Written, ability, change, operation,
};
use crate::rules::{Owner, Rules, Subject, Wish};

const DEVICE: &str = "/dev/fuse";
const THREAD: &str = "rikka-android-files";
const THREADS: usize = 4;
const VALID_SECONDS: u64 = 1;
const FILES_USER: u32 = 1023;
const EVERYBODY: u32 = 9997;
const FOLDER_MODE: u32 = libc::S_IFDIR | 0o2771;
const FILE_MODE: u32 = libc::S_IFREG | 0o660;
const SYSTEM: u32 = 1000;
const APPS: &str = "Android";

type Outcome<T> = Result<T, i32>;

/// Opens the device a file system is served over. It has to be opened by a
/// process of the same user namespace that mounts it.
pub fn open_device() -> io::Result<File> {
    File::options().read(true).write(true).open(DEVICE)
}

#[derive(Debug)]
enum Handle {
    File(File),
    Folder(Vec<OsString>),
}

struct Server<R> {
    device: File,
    folders: Folders,
    rules: R,
    nodes: Mutex<Nodes>,
    handles: Mutex<BTreeMap<u64, Arc<Handle>>>,
    last_handle: AtomicU64,
    cases: Cases,
}

/// Answers the kernel over `device` until the file system is gone.
pub fn serve(device: File, folders: Folders, rules: impl Rules) -> io::Result<()> {
    let server = Arc::new(Server {
        device,
        folders,
        rules,
        nodes: Mutex::default(),
        handles: Mutex::default(),
        last_handle: AtomicU64::new(0),
        cases: Cases::default(),
    });
    for _ in 0..THREADS {
        let server = Arc::clone(&server);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || server.run())?;
    }
    Ok(())
}

fn number_of(error: &io::Error) -> i32 {
    error.raw_os_error().unwrap_or(libc::EIO)
}

fn failed(error: io::Error) -> i32 {
    number_of(&error)
}

struct Arguments<'a>(&'a [u8]);

impl<'a> Arguments<'a> {
    fn take<T: Pod>(&mut self) -> Outcome<T> {
        let (part, rest) = self
            .0
            .split_at_checked(size_of::<T>())
            .ok_or(libc::EINVAL)?;
        self.0 = rest;
        Ok(pod_read_unaligned(part))
    }

    fn name(&mut self) -> Outcome<&'a OsStr> {
        let end = self
            .0
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(libc::EINVAL)?;
        let name = OsStr::from_bytes(&self.0[..end]);
        self.0 = &self.0[end + 1..];
        match name.as_bytes() {
            b"" | b"." | b".." => Err(libc::EINVAL),
            _ => Ok(name),
        }
    }
}

fn attributes(node: u64, metadata: &Metadata) -> Attributes {
    Attributes {
        inode: node,
        size: metadata.size(),
        blocks: metadata.blocks(),
        accessed: metadata.atime() as u64,
        modified: metadata.mtime() as u64,
        changed: metadata.ctime() as u64,
        accessed_nanoseconds: metadata.atime_nsec() as u32,
        modified_nanoseconds: metadata.mtime_nsec() as u32,
        changed_nanoseconds: metadata.ctime_nsec() as u32,
        mode: match metadata.is_dir() {
            true => FOLDER_MODE,
            false => FILE_MODE,
        },
        links: 1,
        user: FILES_USER,
        group: EVERYBODY,
        block_len: metadata.blksize() as u32,
        ..Attributes::default()
    }
}

fn is_private(path: &Path) -> bool {
    path.starts_with(APPS)
}

fn valid(path: &Path) -> u64 {
    match is_private(path) {
        true => 0,
        false => VALID_SECONDS,
    }
}

impl<R: Rules> Server<R> {
    fn run(&self) {
        let mut buffer = vec![0; LARGEST_WRITE as usize + 4096];
        loop {
            let len = match (&self.device).read(&mut buffer) {
                Ok(len) => len,
                Err(error) => match error.raw_os_error() {
                    Some(libc::EINTR | libc::ENOENT | libc::EAGAIN) => continue,
                    Some(libc::ENODEV) => return,
                    _ => return tracing::error!(%error, "shared files are gone"),
                },
            };
            let mut arguments = Arguments(&buffer[..len]);
            let Ok(request) = arguments.take::<Incoming>() else {
                continue;
            };
            self.answer(&request, arguments);
        }
    }

    fn reply(&self, request: &Incoming, answer: Outcome<&[u8]>) {
        let (error, body) = match answer {
            Ok(body) => (0, body),
            Err(error) => (-error, &[][..]),
        };
        let header = Outgoing {
            len: (size_of::<Outgoing>() + body.len()) as u32,
            error,
            unique: request.unique,
        };
        let parts = [IoSlice::new(bytes_of(&header)), IoSlice::new(body)];
        if let Err(error) = rustix::io::writev(&self.device, &parts)
            && error != rustix::io::Errno::NOENT
        {
            tracing::debug!(%error, operation = request.operation, "kernel takes no answer");
        }
    }

    fn answer(&self, request: &Incoming, mut arguments: Arguments<'_>) {
        tracing::trace!(
            operation = request.operation,
            node = request.node,
            user = request.user
        );
        match request.operation {
            operation::FORGET => {
                if let Ok(forget) = arguments.take::<Forget>() {
                    self.nodes.lock().forget(request.node, forget.times);
                }
                return;
            }
            operation::BATCH_FORGET => {
                let mut nodes = self.nodes.lock();
                let count = arguments.take::<ForgetSome>().map_or(0, |some| some.count);
                for _ in 0..count {
                    let Ok(one) = arguments.take::<ForgetOne>() else {
                        break;
                    };
                    nodes.forget(one.node, one.times);
                }
                return;
            }
            operation::INTERRUPT => return,
            _ => {}
        }
        let answer = self.perform(request, &mut arguments);
        self.reply(request, answer.as_deref().map_err(|error| *error));
    }

    fn perform(&self, request: &Incoming, arguments: &mut Arguments<'_>) -> Outcome<Vec<u8>> {
        let bytes = |message: &[u8]| Ok(message.to_vec());
        match request.operation {
            operation::INIT => bytes(bytes_of(&init(&arguments.take()?)?)),
            operation::DESTROY => Ok(Vec::new()),
            operation::LOOKUP => bytes(bytes_of(&self.look_up(request, arguments.name()?)?)),
            operation::GETATTR => {
                let path = self.path(request.node)?;
                let metadata = self.metadata(&path)?;
                bytes(bytes_of(&self.told(request.node, &path, &metadata)))
            }
            operation::SETATTR => self.set_attributes(request, &arguments.take()?),
            operation::MKNOD => {
                let make: MakeNode = arguments.take()?;
                if make.mode & libc::S_IFMT != libc::S_IFREG {
                    return Err(libc::EPERM);
                }
                let name = arguments.name()?;
                self.create(request, name, libc::O_WRONLY as u32)?;
                bytes(bytes_of(&self.look_up(request, name)?))
            }
            operation::MKDIR => {
                let _make: MakeFolder = arguments.take()?;
                let name = arguments.name()?;
                let path = self.path(request.node)?.join(name);
                self.permit(request.user, &path, true, None, Wish::Create)?;
                let real = self.folders.real(&path);
                fs::create_dir(&real).map_err(failed)?;
                self.made(request.user, &real);
                bytes(bytes_of(&self.look_up(request, name)?))
            }
            operation::UNLINK | operation::RMDIR => {
                self.remove(request, arguments.name()?)?;
                Ok(Vec::new())
            }
            operation::RENAME => {
                let Rename { folder } = arguments.take()?;
                self.rename(request, folder, 0, arguments)
            }
            operation::RENAME2 => {
                let RenameWithFlags { folder, flags, .. } = arguments.take()?;
                self.rename(request, folder, flags, arguments)
            }
            operation::OPEN => {
                let open: Open = arguments.take()?;
                bytes(bytes_of(&self.open(request, open.flags)?))
            }
            operation::CREATE => {
                let create: Create = arguments.take()?;
                let name = arguments.name()?;
                let file = self.create(request, name, create.flags)?;
                let entry = self.look_up(request, name)?;
                let opened = self.keep(Handle::File(file));
                Ok([bytes_of(&entry), bytes_of(&opened)].concat())
            }
            operation::READ => {
                let read: Read = arguments.take()?;
                let handle = self.handle(read.handle)?;
                let mut content = vec![0; read.size as usize];
                let mut len = 0;
                while len < content.len() {
                    let offset = read.offset + len as u64;
                    match file(&handle)?.read_at(&mut content[len..], offset) {
                        Ok(0) => break,
                        Ok(more) => len += more,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) => return Err(failed(error)),
                    }
                }
                content.truncate(len);
                Ok(content)
            }
            operation::WRITE => {
                let write: Write = arguments.take()?;
                let content = arguments.0.get(..write.size as usize).ok_or(libc::EINVAL)?;
                let handle = self.handle(write.handle)?;
                file(&handle)?
                    .write_all_at(content, write.offset)
                    .map_err(failed)?;
                bytes(bytes_of(&Written {
                    size: write.size,
                    padding: 0,
                }))
            }
            operation::STATFS => bytes(bytes_of(&self.space(request.node)?)),
            operation::RELEASE | operation::RELEASEDIR => {
                let release: Release = arguments.take()?;
                self.handles.lock().remove(&release.handle);
                Ok(Vec::new())
            }
            operation::FSYNC => {
                let sync: Sync = arguments.take()?;
                file(&*self.handle(sync.handle)?)?
                    .sync_all()
                    .map_err(failed)?;
                Ok(Vec::new())
            }
            operation::FLUSH | operation::FSYNCDIR => Ok(Vec::new()),
            operation::OPENDIR => bytes(bytes_of(&self.open_folder(request)?)),
            operation::READDIR => self.list(request, &arguments.take()?, false),
            operation::READDIRPLUS => self.list(request, &arguments.take()?, true),
            operation::ACCESS => {
                let Access { mask, .. } = arguments.take()?;
                let path = self.path(request.node)?;
                let is_folder = self.metadata(&path)?.is_dir();
                let wants = |bit: libc::c_int| mask & bit as u32 != 0;
                if wants(libc::W_OK) {
                    let wish = match is_folder {
                        true => Wish::Create,
                        false => Wish::Write,
                    };
                    self.permit_known(request.user, &path, is_folder, wish)?;
                }
                if wants(libc::R_OK) {
                    self.permit_known(request.user, &path, is_folder, Wish::Read)?;
                }
                if wants(libc::X_OK) && !is_folder {
                    return Err(libc::EACCES);
                }
                Ok(Vec::new())
            }
            operation::FALLOCATE => {
                let allocate: Allocate = arguments.take()?;
                let handle = self.handle(allocate.handle)?;
                let done = unsafe {
                    libc::fallocate(
                        file(&handle)?.as_raw_fd(),
                        allocate.mode as i32,
                        allocate.offset as i64,
                        allocate.len as i64,
                    )
                };
                match done {
                    0 => Ok(Vec::new()),
                    _ => Err(failed(io::Error::last_os_error())),
                }
            }
            operation::LSEEK => {
                let seek: Seek = arguments.take()?;
                let handle = self.handle(seek.handle)?;
                let file = file(&handle)?;
                let offset = unsafe {
                    libc::lseek(file.as_raw_fd(), seek.offset as i64, seek.whence as i32)
                };
                match offset {
                    -1 => Err(failed(io::Error::last_os_error())),
                    offset => bytes(bytes_of(&Sought {
                        offset: offset as u64,
                    })),
                }
            }
            _ => Err(libc::ENOSYS),
        }
    }

    fn path(&self, node: u64) -> Outcome<PathBuf> {
        self.nodes.lock().path(node).ok_or(libc::ENOENT)
    }

    fn metadata(&self, path: &Path) -> Outcome<Metadata> {
        let metadata = fs::metadata(self.folders.real(path)).map_err(failed)?;
        let is_shown = match metadata.is_dir() {
            true => !self.is_shown_elsewhere(path),
            false => metadata.is_file(),
        };
        is_shown.then_some(metadata).ok_or(libc::ENOENT)
    }

    /// Whether a folder is a link to one that is shared anyway, or to one it
    /// lies in, so that whoever looks through all folders sees each file once
    /// and comes to an end.
    fn is_shown_elsewhere(&self, path: &Path) -> bool {
        let real = self.folders.real(path);
        let is_link = fs::symlink_metadata(&real).is_ok_and(|link| link.is_symlink());
        let Some(target) = is_link.then(|| fs::canonicalize(&real).ok()).flatten() else {
            return false;
        };
        let real = |folder: &Path| fs::canonicalize(self.folders.real(folder)).ok();
        let mut tops = self.folders.tops().filter_map(|top| real(top.as_ref()));
        let mut above = path.ancestors().skip(1).filter_map(real);
        tops.any(|top| target.starts_with(&top) || top.starts_with(&target))
            || above.any(|folder| folder == target)
    }

    fn told(&self, node: u64, path: &Path, metadata: &Metadata) -> AttributesOut {
        AttributesOut {
            valid: valid(path),
            attributes: attributes(node, metadata),
            ..AttributesOut::default()
        }
    }

    fn permit(
        &self,
        user: u32,
        path: &Path,
        is_folder: bool,
        owner: Option<&Owner>,
        wish: Wish,
    ) -> Outcome<()> {
        let subject = Subject {
            path,
            is_folder,
            owner,
        };
        let is_allowed = user <= SYSTEM || self.rules.allow(user, subject, wish);
        is_allowed.then_some(()).ok_or(libc::EACCES)
    }

    fn permit_known(&self, user: u32, path: &Path, is_folder: bool, wish: Wish) -> Outcome<()> {
        let owner = owner(&self.folders.real(path));
        self.permit(user, path, is_folder, owner.as_ref(), wish)
    }

    fn look_up(&self, request: &Incoming, name: &OsStr) -> Outcome<Entry> {
        let folder = self.path(request.node)?;
        let mut path = folder.join(name);
        let mut found = self.metadata(&path);
        let mut known = name.to_owned();
        if matches!(found, Err(libc::ENOENT))
            && let Some(other) = self.cases.find(&self.folders.real(&folder), name)
        {
            known = other;
            path = folder.join(&known);
            found = self.metadata(&path);
        }
        let metadata = found?;
        let seen = self.permit_known(request.user, &path, metadata.is_dir(), Wish::See);
        seen.map_err(|_| libc::ENOENT)?;
        let node = self.nodes.lock().tell(request.node, &known);
        Ok(Entry {
            node,
            entry_valid: valid(&path),
            attributes_valid: valid(&path),
            attributes: attributes(node, &metadata),
            ..Entry::default()
        })
    }

    fn set_attributes(&self, request: &Incoming, wanted: &SetAttributes) -> Outcome<Vec<u8>> {
        let path = self.path(request.node)?;
        let real = self.folders.real(&path);
        let is_folder = self.metadata(&path)?.is_dir();
        let has = |bit: u32| wanted.valid & bit != 0;
        let open = match has(change::HANDLE) {
            true => Some(self.handle(wanted.handle)?),
            false => None,
        };
        if has(change::SIZE | change::ACCESSED | change::MODIFIED) && open.is_none() {
            self.permit_known(request.user, &path, is_folder, Wish::Write)?;
        }
        if has(change::SIZE) {
            match &open {
                Some(handle) => file(handle)?.set_len(wanted.size),
                None => File::options()
                    .write(true)
                    .open(&real)
                    .and_then(|file| file.set_len(wanted.size)),
            }
            .map_err(failed)?;
        }
        let time = |bit, now, seconds: u64, nanoseconds: u32| libc::timespec {
            tv_sec: seconds as i64,
            tv_nsec: match (has(now), has(bit)) {
                (true, _) => libc::UTIME_NOW,
                (false, true) => nanoseconds.into(),
                (false, false) => libc::UTIME_OMIT,
            },
        };
        if has(change::ACCESSED | change::MODIFIED | change::ACCESSED_NOW | change::MODIFIED_NOW) {
            let times = [
                time(
                    change::ACCESSED,
                    change::ACCESSED_NOW,
                    wanted.accessed,
                    wanted.accessed_nanoseconds,
                ),
                time(
                    change::MODIFIED,
                    change::MODIFIED_NOW,
                    wanted.modified,
                    wanted.modified_nanoseconds,
                ),
            ];
            let real = c_path(&real).map_err(failed)?;
            if unsafe { libc::utimensat(libc::AT_FDCWD, real.as_ptr(), times.as_ptr(), 0) } != 0 {
                return Err(failed(io::Error::last_os_error()));
            }
        }
        let metadata = self.metadata(&path)?;
        Ok(bytes_of(&self.told(request.node, &path, &metadata)).to_vec())
    }

    fn create(&self, request: &Incoming, name: &OsStr, flags: u32) -> Outcome<File> {
        let path = self.path(request.node)?.join(name);
        self.permit(request.user, &path, false, None, Wish::Create)?;
        let real = self.folders.real(&path);
        let kept = flags as i32 & (libc::O_EXCL | libc::O_TRUNC);
        let created = File::options()
            .read(true)
            .write(true)
            .create(true)
            .custom_flags(kept)
            .open(&real)
            .map_err(failed)?;
        self.made(request.user, &real);
        Ok(created)
    }

    fn made(&self, user: u32, real: &Path) {
        set_owner(real, self.rules.package_of(user).as_ref());
        if let (Some(folder), Some(name)) = (real.parent(), real.file_name()) {
            self.cases.add(folder, name);
        }
    }

    fn remove(&self, request: &Incoming, name: &OsStr) -> Outcome<()> {
        let path = self.path(request.node)?.join(name);
        let is_folder = self.metadata(&path)?.is_dir();
        if self.folders.is_fixed(&path) {
            return Err(libc::EBUSY);
        }
        self.permit_known(request.user, &path, is_folder, Wish::Write)?;
        let real = self.folders.real(&path);
        match request.operation {
            operation::RMDIR => fs::remove_dir(real),
            _ => fs::remove_file(real),
        }
        .map_err(failed)?;
        self.nodes.lock().remove(request.node, name);
        Ok(())
    }

    fn rename(
        &self,
        request: &Incoming,
        folder: u64,
        flags: u32,
        arguments: &mut Arguments<'_>,
    ) -> Outcome<Vec<u8>> {
        let (old, new) = (arguments.name()?, arguments.name()?);
        let from = self.path(request.node)?.join(old);
        let to = self.path(folder)?.join(new);
        if flags & !libc::RENAME_NOREPLACE != 0 {
            return Err(libc::EINVAL);
        }
        if self.folders.is_fixed(&from) || self.folders.is_fixed(&to) {
            return Err(libc::EBUSY);
        }
        let is_folder = self.metadata(&from)?.is_dir();
        self.permit_known(request.user, &from, is_folder, Wish::Write)?;
        match self.metadata(&to) {
            Ok(there) => {
                if flags & libc::RENAME_NOREPLACE != 0 {
                    return Err(libc::EEXIST);
                }
                self.permit_known(request.user, &to, there.is_dir(), Wish::Write)?;
            }
            Err(_) => self.permit(request.user, &to, is_folder, None, Wish::Create)?,
        }
        fs::rename(self.folders.real(&from), self.folders.real(&to)).map_err(failed)?;
        self.nodes.lock().rename((request.node, old), (folder, new));
        Ok(Vec::new())
    }

    fn open(&self, request: &Incoming, flags: u32) -> Outcome<Opened> {
        let path = self.path(request.node)?;
        let access = flags as i32 & libc::O_ACCMODE;
        let truncates = flags as i32 & libc::O_TRUNC != 0;
        let writes = access != libc::O_RDONLY || truncates;
        if access != libc::O_WRONLY {
            self.permit_known(request.user, &path, false, Wish::Read)?;
        }
        if writes {
            self.permit_known(request.user, &path, false, Wish::Write)?;
        }
        let file = File::options()
            .read(true)
            .write(writes)
            .truncate(truncates)
            .open(self.folders.real(&path))
            .map_err(failed)?;
        Ok(self.keep(Handle::File(file)))
    }

    fn keep(&self, handle: Handle) -> Opened {
        let number = self.last_handle.fetch_add(1, Ordering::Relaxed) + 1;
        self.handles.lock().insert(number, Arc::new(handle));
        Opened {
            handle: number,
            ..Opened::default()
        }
    }

    fn handle(&self, number: u64) -> Outcome<Arc<Handle>> {
        self.handles.lock().get(&number).cloned().ok_or(libc::EBADF)
    }

    fn open_folder(&self, request: &Incoming) -> Outcome<Opened> {
        let path = self.path(request.node)?;
        let real = self.folders.real(&path);
        let mut names = Vec::new();
        for entry in fs::read_dir(real).map_err(failed)?.flatten() {
            names.push(entry.file_name());
        }
        if path.as_os_str().is_empty() {
            let tops = self.folders.tops().map(OsString::from);
            names.extend(tops);
            names.sort_unstable();
            names.dedup();
        }
        Ok(self.keep(Handle::Folder(names)))
    }

    fn sees(&self, user: u32, path: &Path) -> Outcome<bool> {
        let is_folder = self.metadata(path)?.is_dir();
        self.permit_known(user, path, is_folder, Wish::See)?;
        Ok(is_folder)
    }

    fn list(&self, request: &Incoming, read: &Read, has_entries: bool) -> Outcome<Vec<u8>> {
        let handle = self.handle(read.handle)?;
        let Handle::Folder(names) = &*handle else {
            return Err(libc::ENOTDIR);
        };
        let folder = self.path(request.node)?;
        let mut listed = Vec::new();
        let start = usize::try_from(read.offset).unwrap_or(usize::MAX);
        for (index, name) in names.iter().enumerate().skip(start) {
            let entry_len = if has_entries { size_of::<Entry>() } else { 0 };
            let len = (entry_len + size_of::<FolderEntry>() + name.len()).next_multiple_of(8);
            if listed.len() + len > read.size as usize {
                break;
            }
            let end = listed.len() + len;
            let is_folder = if has_entries {
                let Ok(entry) = self.look_up(request, name) else {
                    continue;
                };
                listed.extend_from_slice(bytes_of(&entry));
                entry.attributes.mode == FOLDER_MODE
            } else {
                match self.sees(request.user, &folder.join(name)) {
                    Ok(is_folder) => is_folder,
                    Err(_) => continue,
                }
            };
            let kind = match is_folder {
                true => libc::DT_DIR,
                false => libc::DT_REG,
            };
            listed.extend_from_slice(bytes_of(&FolderEntry {
                inode: u64::MAX,
                offset: index as u64 + 1,
                name_len: name.len() as u32,
                kind: kind.into(),
            }));
            listed.extend_from_slice(name.as_bytes());
            listed.resize(end, 0);
        }
        Ok(listed)
    }

    fn space(&self, node: u64) -> Outcome<Space> {
        let real = self.folders.real(&self.path(node)?);
        let space = rustix::fs::statvfs(&real).map_err(|error| error.raw_os_error())?;
        Ok(Space {
            blocks: space.f_blocks,
            free: space.f_bfree,
            available: space.f_bavail,
            files: space.f_files,
            free_files: space.f_ffree,
            block_len: space.f_bsize as u32,
            longest_name: space.f_namemax as u32,
            fragment_len: space.f_frsize as u32,
            ..Space::default()
        })
    }
}

fn file(handle: &Handle) -> Outcome<&File> {
    match handle {
        Handle::File(file) => Ok(file),
        Handle::Folder(_) => Err(libc::EISDIR),
    }
}

fn init(asked: &InitIn) -> Outcome<InitOut> {
    if asked.major != VERSION {
        return Err(libc::EPROTO);
    }
    let wanted = ability::ASYNC_READ
        | ability::ATOMIC_O_TRUNC
        | ability::BIG_WRITES
        | ability::AUTO_INVAL_DATA
        | ability::DO_READDIRPLUS
        | ability::READDIRPLUS_AUTO
        | ability::PARALLEL_DIROPS
        | ability::MAX_PAGES;
    Ok(InitOut {
        major: VERSION,
        minor: MINOR_VERSION.min(asked.minor),
        most_read_ahead: asked.most_read_ahead,
        flags: asked.flags & wanted,
        most_background: 16,
        congestion_threshold: 12,
        largest_write: LARGEST_WRITE,
        time_granularity: 1,
        most_pages: PAGES,
        ..InitOut::default()
    })
}

const _: () = assert!(HEADER_LEN == 40);
