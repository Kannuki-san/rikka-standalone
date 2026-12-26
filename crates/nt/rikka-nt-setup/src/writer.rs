use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Permissions};
use std::io::{self, Write as _};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use rikka_nt_files::{MARKS, Marks, REPARSE, STREAM, flag, marked};
use rikka_sync::Mutex;
use rikka_wim::{Blob, BlobReader, Hash, ReparsePoint, Wim};
use rustix::fs::{Timespec, Timestamps, XattrFlags, futimens, ioctl_ficlone};

use crate::error::{At, Error, Result};
use crate::links;
use crate::plan::{Plan, Target, Traits};
use crate::progress::Progress;
use crate::remote::Remote;

const IGNORED: u32 = flag::ARCHIVE | flag::READ_ONLY | NOT_INDEXED;
const NOT_INDEXED: u32 = 0x2000;
const MEMORY_LIMIT: usize = 1 << 30;

#[derive(Debug)]
pub(crate) struct Writer<'a> {
    pub(crate) drive: &'a Path,
    pub(crate) wim: &'a Wim<Remote>,
    pub(crate) progress: &'a Progress,
    pub(crate) small: Mutex<HashMap<Hash, Vec<u8>>>,
}

fn timespec(time: u64) -> Timespec {
    const TICKS_PER_SECOND: i64 = 10_000_000;
    const UNIX_EPOCH_IN_TICKS: i64 = 116_444_736_000_000_000;
    let ticks = time.cast_signed().saturating_sub(UNIX_EPOCH_IN_TICKS);
    Timespec {
        tv_sec: ticks.div_euclid(TICKS_PER_SECOND),
        tv_nsec: ticks.rem_euclid(TICKS_PER_SECOND) * 100,
    }
}

fn is_done(path: &Path, len: u64, traits: &Traits) -> bool {
    let time = timespec(traits.written);
    fs::symlink_metadata(path).is_ok_and(|known| {
        known.is_file()
            && known.len() == len
            && (known.mtime(), known.mtime_nsec()) == (time.tv_sec, time.tv_nsec)
    })
}

fn set_attribute(file: &File, name: &str, value: &[u8]) -> io::Result<()> {
    rustix::fs::fsetxattr(file, name, value, XattrFlags::empty()).map_err(Into::into)
}

fn reparse_head(tag: u32, len: usize) -> [u8; 8] {
    let mut head = [0; 8];
    head[..4].copy_from_slice(&tag.to_le_bytes());
    head[4..6].copy_from_slice(&(len as u16).to_le_bytes());
    head
}

impl Writer<'_> {
    pub(crate) fn write(&self, plan: &Plan) -> Result<()> {
        for folder in &plan.folders {
            let path = self.drive.join(&folder.path);
            match fs::create_dir(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                made => made.at(&path)?,
            }
        }
        self.write_contents(plan)?;
        for target in &plan.empty {
            self.progress.check()?;
            let path = self.drive.join(&target.path);
            if !is_done(&path, 0, &target.traits) {
                self.create(&path)?;
                self.complete(&path, &target.traits)?;
            }
            self.link_names(&path, target)?;
        }
        for link in plan.links.iter().filter(|link| !self.has_link(link)) {
            self.write_link(link)?;
        }
        for folder in plan.folders.iter().rev() {
            self.complete(&self.drive.join(&folder.path), &folder.traits)?;
        }
        Ok(())
    }

    fn write_contents(&self, plan: &Plan) -> Result<()> {
        let most = thread::available_parallelism().map_or(1, usize::from);
        let threads = most
            .min(MEMORY_LIMIT / self.wim.reader_size().max(1))
            .max(1);
        let small = self.wanted_small(plan)?;
        let extra = small
            .iter()
            .filter(|blob| !plan.files.contains_key(&blob.hash));
        let groups = self.wim.schedule(plan.blobs.iter().chain(extra).copied());
        let small: HashSet<_> = small.iter().map(|blob| blob.hash).collect();
        let later = Mutex::new(Vec::new());
        let next = AtomicUsize::new(0);
        let has_failed = AtomicBool::new(false);
        let work = || -> Result<()> {
            let mut reader = self.wim.reader();
            while let Some(group) = groups.get(next.fetch_add(1, Ordering::Relaxed)) {
                for blob in group {
                    if has_failed.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    let targets = plan.files.get(&blob.hash).map_or(&[][..], Vec::as_slice);
                    let written = if small.contains(&blob.hash) {
                        self.keep_small(&mut reader, blob)
                    } else {
                        Ok(())
                    };
                    written
                        .and_then(|()| self.write_files(&mut reader, blob, targets, &later))
                        .inspect_err(|_| has_failed.store(true, Ordering::Relaxed))?;
                }
            }
            Ok(())
        };
        thread::scope(|scope| {
            let helpers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            helpers
                .into_iter()
                .map(|helper| match helper.join() {
                    Ok(done) => done,
                    Err(panic) => std::panic::resume_unwind(panic),
                })
                .fold(Ok(()), Result::and)
        })?;
        for target in later.into_inner() {
            self.progress.check()?;
            self.complete(&self.drive.join(&target.path), &target.traits)?;
        }
        Ok(())
    }

    fn wanted_small(&self, plan: &Plan) -> Result<Vec<Blob>> {
        const LARGEST: u64 = 1 << 20;
        let has_small = |target: &&Target| target.traits.small().next().is_some();
        let files = plan.blobs.iter().flat_map(|blob| {
            let targets = plan.files[&blob.hash].iter().filter(has_small);
            targets
                .filter(|target| !is_done(&self.drive.join(&target.path), blob.len, &target.traits))
        });
        let links = plan.links.iter().filter(|link| !self.has_link(link));
        let others = plan.folders.iter().chain(&plan.empty).chain(links);
        let hashes: HashSet<_> = files
            .chain(others)
            .flat_map(|target| target.traits.small())
            .collect();
        hashes
            .into_iter()
            .map(|hash| {
                let blob = self.wim.blob(&hash).filter(|blob| blob.len <= LARGEST);
                Ok(*blob.ok_or(rikka_wim::Error::Damaged("a stream of a file"))?)
            })
            .collect()
    }

    fn keep_small(&self, reader: &mut BlobReader<'_, Remote>, blob: &Blob) -> Result<()> {
        self.progress.check()?;
        let mut bytes = Vec::new();
        reader.read(blob, |piece| {
            bytes.extend_from_slice(piece);
            Ok(())
        })?;
        self.small.lock().insert(blob.hash, bytes);
        Ok(())
    }

    fn has_link(&self, link: &Target) -> bool {
        self.drive.join(&link.path).is_symlink()
    }

    fn write_files<'t>(
        &self,
        reader: &mut BlobReader<'_, Remote>,
        blob: &Blob,
        targets: &'t [Target],
        later: &Mutex<Vec<&'t Target>>,
    ) -> Result<()> {
        let mut written: Option<PathBuf> = None;
        for target in targets {
            self.progress.check()?;
            let path = self.drive.join(&target.path);
            if is_done(&path, blob.len, &target.traits) {
                self.progress.add_found(blob.len);
            } else {
                match &written {
                    Some(source) => self.share(source, &path, blob.len)?,
                    None => self.unpack(reader, blob, &path)?,
                }
                if target.traits.small().next().is_some() {
                    later.lock().push(target);
                } else {
                    self.complete(&path, &target.traits)?;
                }
            }
            self.link_names(&path, target)?;
            written.get_or_insert(path);
        }
        Ok(())
    }

    fn create(&self, path: &Path) -> Result<File> {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error).at(path),
            _ => {}
        }
        File::create_new(path).at(path)
    }

    fn unpack(&self, reader: &mut BlobReader<'_, Remote>, blob: &Blob, path: &Path) -> Result<()> {
        let mut file = self.create(path)?;
        let mut is_cancelled = false;
        let written = reader.read(blob, |piece| {
            if self.progress.check().is_err() {
                is_cancelled = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            file.write_all(piece)?;
            self.progress.add(piece.len() as u64);
            Ok(())
        });
        match written {
            _ if is_cancelled => Err(Error::Cancelled),
            Err(rikka_wim::Error::Write(source)) => Err(source).at(path),
            written => Ok(written?),
        }
    }

    fn share(&self, source: &Path, path: &Path, len: u64) -> Result<()> {
        let from = File::open(source).at(source)?;
        let to = self.create(path)?;
        if ioctl_ficlone(&to, &from).is_err() {
            io::copy(&mut &from, &mut &to).at(path)?;
        }
        self.progress.add(len);
        Ok(())
    }

    fn link_names(&self, path: &Path, target: &Target) -> Result<()> {
        for name in &target.other_names {
            let name = self.drive.join(name);
            match fs::hard_link(path, &name) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    if !rikka_fs::is_same_file(&File::open(path).at(path)?, &name).at(&name)? {
                        fs::remove_file(&name).at(&name)?;
                        fs::hard_link(path, &name).at(&name)?;
                    }
                }
                linked => linked.at(&name)?,
            }
        }
        Ok(())
    }

    fn small(&self, hash: Option<Hash>) -> Result<Vec<u8>> {
        let Some(hash) = hash else {
            return Ok(Vec::new());
        };
        let known = self.small.lock().get(&hash).cloned();
        Ok(known.ok_or(rikka_wim::Error::Damaged("a stream of a file"))?)
    }

    fn write_link(&self, link: &Target) -> Result<()> {
        let Some(ReparsePoint { tag, data }) = link.traits.reparse else {
            return Ok(());
        };
        let path = self.drive.join(&link.path);
        let is_directory = link.traits.attributes & flag::DIRECTORY != 0;
        let data = self.small(data)?;
        let Some(target) = links::target(&link.path, tag, &data, is_directory) else {
            tracing::warn!(path = %link.path.display(), "left out link to another drive");
            return Ok(());
        };
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error).at(&path),
            _ => {}
        }
        std::os::unix::fs::symlink(target, &path).at(&path)
    }

    fn complete(&self, path: &Path, traits: &Traits) -> Result<()> {
        const FOLDER_MODE: u32 = 0o755;
        const FILE_MODE: u32 = 0o644;
        const READ_ONLY_MODE: u32 = 0o444;
        let is_directory = traits.attributes & flag::DIRECTORY != 0;
        let file = File::open(path).at(path)?;
        let mut mode = match traits.attributes {
            _ if is_directory => FOLDER_MODE,
            attributes if attributes & flag::READ_ONLY != 0 => READ_ONLY_MODE,
            _ => FILE_MODE,
        };
        let ignored = if is_directory { NOT_INDEXED } else { IGNORED };
        if traits.attributes & flag::SETTABLE & !ignored != 0 {
            let marks = Marks {
                flags: Some(traits.attributes & flag::SETTABLE),
                created: None,
            };
            set_attribute(&file, MARKS, &marks.encode()).at(path)?;
            mode = marked(mode);
        }
        for (name, hash) in &traits.streams {
            let contents = self.small(*hash)?;
            match set_attribute(&file, &format!("{STREAM}{name}"), &contents) {
                Ok(()) => mode = marked(mode),
                Err(error) => {
                    tracing::warn!(path = %path.display(), name, %error, "left out stream");
                }
            }
        }
        if let Some(ReparsePoint { tag, data }) = traits.reparse {
            let data = self.small(data)?;
            let bytes = [&reparse_head(tag, data.len())[..], &data].concat();
            set_attribute(&file, REPARSE, &bytes).at(path)?;
            mode = marked(mode);
        }
        file.set_permissions(Permissions::from_mode(mode))
            .at(path)?;
        let time = timespec(traits.written);
        let times = Timestamps {
            last_access: time,
            last_modification: time,
        };
        futimens(&file, &times).at(path)
    }
}
