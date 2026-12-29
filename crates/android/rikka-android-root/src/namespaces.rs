use std::ffi::OsString;
use std::io::{self, Read as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::{Error, Identities, Result};

const HELPERS: &str = "/run/wrappers/bin";
const MAP_USERS: &str = "newuidmap";
const MAP_GROUPS: &str = "newgidmap";

/// Gives the calling process users, mounts, processes and message queues of
/// its own, and makes it the administrator among them. What it starts from now
/// on is seen by nobody outside.
///
/// The process must have one thread only.
pub fn separate(identities: &Identities) -> Result<()> {
    let process = std::process::id().to_string();
    let (mut unmapped, mut mapper_start) = io::pipe().map_err(Error::Namespaces)?;
    let (mut mapped, mapper_end) = io::pipe().map_err(Error::Namespaces)?;
    match unsafe { libc::fork() } {
        -1 => return Err(Error::Namespaces(io::Error::last_os_error())),
        0 => {
            drop(mapper_start);
            drop(mapped);
            let _ = unmapped.read(&mut [0]);
            let result = map(MAP_USERS, &process, identities.user_arguments())
                .and_then(|()| map(MAP_GROUPS, &process, identities.group_arguments()));
            if let Err(error) = &result {
                let _ = write!(&mapper_end, "{error}");
            }
            unsafe { libc::_exit(i32::from(result.is_err())) }
        }
        mapper => {
            drop(unmapped);
            drop(mapper_end);
            let flags =
                libc::CLONE_NEWUSER | libc::CLONE_NEWNS | libc::CLONE_NEWIPC | libc::CLONE_NEWPID;
            let is_separate = unsafe { libc::unshare(flags) } == 0;
            let error = io::Error::last_os_error();
            let _ = mapper_start.write_all(&[u8::from(is_separate)]);
            drop(mapper_start);
            let mut problem = String::new();
            let _ = mapped.read_to_string(&mut problem);
            unsafe { libc::waitpid(mapper, std::ptr::null_mut(), 0) };
            if !is_separate {
                return Err(Error::Namespaces(error));
            }
            if !problem.is_empty() {
                let helper = if problem.contains(MAP_GROUPS) {
                    MAP_GROUPS
                } else {
                    MAP_USERS
                };
                return Err(Error::Map(helper));
            }
        }
    }
    let is_root = unsafe {
        libc::setresgid(0, 0, 0) == 0
            && libc::setresuid(0, 0, 0) == 0
            && libc::setgroups(0, std::ptr::null()) == 0
    };
    if is_root && unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1) } == 0 {
        Ok(())
    } else {
        Err(Error::Namespaces(io::Error::last_os_error()))
    }
}

/// Lets the mounts of this process change without those of the processes it
/// shares them with.
pub fn separate_mounts() -> Result<()> {
    match unsafe { libc::unshare(libc::CLONE_NEWNS) } {
        0 => Ok(()),
        _ => Err(Error::Namespaces(io::Error::last_os_error())),
    }
}

fn map(helper: &'static str, process: &str, numbers: Vec<String>) -> Result<()> {
    let installed = Path::new(HELPERS).join(helper);
    let program = if installed.exists() {
        installed.into_os_string()
    } else {
        OsString::from(helper)
    };
    let status = Command::new(program)
        .arg0(helper)
        .arg(process)
        .args(numbers)
        .stdin(Stdio::null())
        .status()
        .map_err(|error| Error::Start(helper, error))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Map(helper))
    }
}
