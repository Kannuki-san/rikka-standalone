use std::ffi::{CString, OsStr};
use std::fs;
use std::io;
use std::os::fd::RawFd;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::ptr;

use crate::{Error, Result};

const PARTITIONS: [&str; 4] = ["system", "system_ext", "product", "apex"];
/// What drivers of the host load their parts from.
const HOST_FOLDERS: [&str; 3] = ["/nix", "/run/opengl-driver", "/sys"];
const HOST_DEVICES: [&str; 11] = [
    "null",
    "zero",
    "full",
    "random",
    "urandom",
    "tty",
    "dri",
    "udmabuf",
    "nvidiactl",
    "nvidia-uvm",
    "nvidia-modeset",
];
const NVIDIA_CARD: &str = "nvidia";
const FOLDERS: [&str; 10] = [
    "acct",
    "cache",
    "config",
    "linkerconfig",
    "metadata",
    "mnt",
    "odm",
    "storage",
    "tmp",
    "vendor",
];
const LINKS: [(&str, &str); 9] = [
    ("/system/bin", "bin"),
    ("/system/etc", "etc"),
    ("/dev/binderfs/binder", "dev/binder"),
    ("/dev/binderfs/hwbinder", "dev/hwbinder"),
    ("/dev/binderfs/vndbinder", "dev/vndbinder"),
    ("/dev/pts/ptmx", "dev/ptmx"),
    ("/proc/self/fd", "dev/fd"),
    ("/storage/self/primary", "sdcard"),
    ("/data/user/0", "data_mirror"),
];
const SHARED_FILES: &str = "rikka-android";
/// Where the files all apps share lie among their data.
const SHARED_FOLDER: &str = "data/media/0";
const READ_ONLY: libc::c_ulong = libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV;

/// Where the parts of the file system come from.
#[derive(Clone, Debug)]
pub struct Layout {
    /// The folder with the partitions of Android, which programs only read.
    pub android: PathBuf,
    /// The folder that becomes `/data`.
    pub data: PathBuf,
    /// The device over which the files all apps share are served. Without it
    /// the folder they lie in is shown as it is.
    pub shared_files: Option<RawFd>,
}

impl Layout {
    /// Puts the file system together on `place`, an empty folder, and makes it
    /// the root of this process. Nothing of the person's files is in it, and
    /// `/vendor` and `/linkerconfig` begin empty.
    ///
    /// The process must have separated itself, and be the first of its
    /// processes.
    pub fn enter(&self, place: &Path) -> Result<()> {
        mount("", Path::new("/"), "", libc::MS_REC | libc::MS_PRIVATE, "")?;
        mount("tmpfs", place, "tmpfs", libc::MS_NOSUID, "mode=0755")?;
        for name in FOLDERS {
            folder(&place.join(name), 0o755)?;
        }
        fs::set_permissions(place.join("tmp"), fs::Permissions::from_mode(0o1777))
            .map_err(|error| Error::Create(place.join("tmp"), error))?;
        for name in PARTITIONS {
            bind(&self.android.join(name), &place.join(name), READ_ONLY)?;
        }
        bind(
            &self.data,
            &place.join("data"),
            libc::MS_NOSUID | libc::MS_NODEV,
        )?;
        shared_folder(place, self.shared_files)?;
        for path in HOST_FOLDERS.map(Path::new) {
            if path.exists() {
                bind(path, &inside(place, path), READ_ONLY)?;
            }
        }
        let processes = place.join("proc");
        folder(&processes, 0o755)?;
        let hidden = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
        mount("proc", &processes, "proc", hidden, "hidepid=invisible")?;
        devices(place)?;
        for (target, name) in LINKS {
            let link = place.join(name);
            symlink(target, &link).map_err(|error| Error::Create(link, error))?;
        }
        change_root(place)
    }
}

/// Makes the folder all apps share, which lies with their data.
fn shared_folder(place: &Path, device: Option<RawFd>) -> Result<()> {
    let storage = place.join("storage");
    let shared = storage.join("emulated/0");
    let flags = libc::MS_NOSUID | libc::MS_NODEV;
    match device {
        Some(device) => {
            folder(&shared, 0o755)?;
            let options = format!("fd={device},rootmode=40000,user_id=0,group_id=0,allow_other");
            mount(SHARED_FILES, &shared, "fuse", flags, &options)?;
        }
        None => bind(&place.join(SHARED_FOLDER), &shared, flags)?,
    }
    let link = storage.join("self/primary");
    folder(&storage.join("self"), 0o755)?;
    symlink("/storage/emulated/0", &link).map_err(|error| Error::Create(link, error))
}

fn devices(place: &Path) -> Result<()> {
    let devices = place.join("dev");
    folder(&devices, 0o755)?;
    let options = libc::MS_NOSUID | libc::MS_NOEXEC;
    mount("tmpfs", &devices, "tmpfs", options, "mode=0755")?;
    let host = Path::new("/dev");
    let cards = fs::read_dir(host)
        .map_err(|error| Error::Read(host.to_owned(), error))?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            let number = name.strip_prefix(NVIDIA_CARD);
            number.is_some_and(|number| number.parse::<u32>().is_ok())
        });
    for name in HOST_DEVICES.map(str::to_owned).into_iter().chain(cards) {
        if host.join(&name).exists() {
            bind(&host.join(&name), &devices.join(&name), libc::MS_NOSUID)?;
        }
    }
    for (name, mode) in [("pts", 0o755), ("socket", 0o755), ("binderfs", 0o755)] {
        folder(&devices.join(name), mode)?;
    }
    let terminals = "newinstance,ptmxmode=0666,mode=0600";
    mount("devpts", &devices.join("pts"), "devpts", options, terminals)?;
    mount("binder", &devices.join("binderfs"), "binder", options, "")?;
    for name in ["binder", "hwbinder", "vndbinder"] {
        let binder = devices.join("binderfs").join(name);
        fs::set_permissions(&binder, fs::Permissions::from_mode(0o666))
            .map_err(|error| Error::Create(binder, error))?;
    }
    Ok(())
}

fn inside(place: &Path, path: &Path) -> PathBuf {
    place.join(path.strip_prefix("/").unwrap_or(path))
}

fn folder(path: &Path, mode: u32) -> Result<()> {
    fs::create_dir_all(path)
        .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(mode)))
        .map_err(|error| Error::Create(path.to_owned(), error))
}

/// Shows a file in the place of another one, which programs only read.
pub fn bind_file(file: &Path, place: &Path) -> Result<()> {
    mount(file, place, "", libc::MS_BIND, "")
}

fn bind(from: &Path, to: &Path, flags: libc::c_ulong) -> Result<()> {
    if from.is_dir() {
        folder(to, 0o755)?;
    } else {
        fs::write(to, []).map_err(|error| Error::Create(to.to_owned(), error))?;
    }
    mount(from, to, "", libc::MS_BIND | libc::MS_REC, "")?;
    let locked = locked_flags(to)?;
    let again = libc::MS_BIND | libc::MS_REMOUNT | flags | locked;
    mount("", to, "", again, "")
}

/// The limits a mount already has, which nobody without rights may lift.
fn locked_flags(path: &Path) -> Result<libc::c_ulong> {
    const LIMITS: [(libc::c_ulong, libc::c_ulong); 6] = [
        (libc::ST_RDONLY, libc::MS_RDONLY),
        (libc::ST_NOSUID, libc::MS_NOSUID),
        (libc::ST_NODEV, libc::MS_NODEV),
        (libc::ST_NOEXEC, libc::MS_NOEXEC),
        (libc::ST_NOATIME, libc::MS_NOATIME),
        (libc::ST_RELATIME, libc::MS_RELATIME),
    ];
    let mut state = unsafe { std::mem::zeroed::<libc::statvfs>() };
    if unsafe { libc::statvfs(text(path.as_os_str()).as_ptr(), &mut state) } != 0 {
        return Err(Error::Mount(path.to_owned(), io::Error::last_os_error()));
    }
    let set = LIMITS.iter().filter(|(limit, _)| state.f_flag & limit != 0);
    Ok(set.fold(0, |flags, (_, flag)| flags | flag))
}

fn mount(
    source: impl AsRef<OsStr>,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    options: &str,
) -> Result<()> {
    let [source, place, kind, options] = [
        source.as_ref(),
        target.as_os_str(),
        kind.as_ref(),
        options.as_ref(),
    ]
    .map(text);
    let or_null = |text: &CString| match text.is_empty() {
        true => ptr::null(),
        false => text.as_ptr(),
    };
    let result = unsafe {
        libc::mount(
            or_null(&source),
            place.as_ptr(),
            or_null(&kind),
            flags,
            or_null(&options).cast(),
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(Error::Mount(target.to_owned(), io::Error::last_os_error())),
    }
}

fn change_root(place: &Path) -> Result<()> {
    let failed = || Error::Mount(place.to_owned(), io::Error::last_os_error());
    let path = text(place.as_os_str());
    unsafe {
        if libc::chdir(path.as_ptr()) != 0
            || libc::syscall(libc::SYS_pivot_root, c".".as_ptr(), c".".as_ptr()) != 0
            || libc::umount2(c".".as_ptr(), libc::MNT_DETACH) != 0
            || libc::chdir(c"/".as_ptr()) != 0
        {
            return Err(failed());
        }
    }
    Ok(())
}

fn text(text: &OsStr) -> CString {
    let bytes = text.as_bytes().iter().copied().filter(|byte| *byte != 0);
    CString::new(bytes.collect::<Vec<_>>()).unwrap_or_default()
}
