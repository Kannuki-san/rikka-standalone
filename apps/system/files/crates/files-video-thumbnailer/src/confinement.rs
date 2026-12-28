use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

use libc::{c_long, c_uint};
use rikka_seccomp::Filter;
use rustix::process::{Resource, Rlimit, setrlimit};

const MOST_MEMORY: u64 = 3 << 30;

const DENIED_CALLS: &[c_long] = &[
    libc::SYS_socket,
    libc::SYS_socketpair,
    libc::SYS_connect,
    libc::SYS_execve,
    libc::SYS_execveat,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_pidfd_getfd,
    libc::SYS_io_uring_setup,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_userfaultfd,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_mount,
];

const LANDLOCK_VERSION: c_uint = 1;
const LANDLOCK_BENEATH_PATH: c_uint = 1;
const EXECUTE: u64 = 1 << 0;
const WRITE_FILE: u64 = 1 << 1;
const REMOVE_AND_MAKE: u64 = 0b1_1111_1111 << 4;
const MAKE_REGULAR: u64 = 1 << 8;
const TRUNCATE: u64 = 1 << 14;
const TRUNCATE_SINCE: c_long = 3;

#[repr(C)]
struct Ruleset {
    handled: u64,
}

#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    folder: i32,
}

pub(crate) fn enter(output: &Path) -> io::Result<()> {
    let memory = Rlimit {
        current: Some(MOST_MEMORY),
        maximum: Some(MOST_MEMORY),
    };
    setrlimit(Resource::Data, memory)?;
    rustix::thread::set_no_new_privs(true)?;
    write_only_beside(output)?;
    Filter::denying(DENIED_CALLS).apply()
}

fn write_only_beside(output: &Path) -> io::Result<()> {
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<Ruleset>(),
            0,
            LANDLOCK_VERSION,
        )
    };
    if version < 1 {
        return Ok(());
    }
    let truncate = match version >= TRUNCATE_SINCE {
        true => TRUNCATE,
        false => 0,
    };
    let ruleset = Ruleset {
        handled: EXECUTE | WRITE_FILE | REMOVE_AND_MAKE | truncate,
    };
    let made = checked(unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const ruleset,
            size_of::<Ruleset>(),
            0,
        )
    })?;
    let rules = unsafe { OwnedFd::from_raw_fd(made as i32) };
    let folder = match output.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let folder = File::open(folder)?;
    let beneath = Beneath {
        allowed: WRITE_FILE | MAKE_REGULAR | truncate,
        folder: folder.as_raw_fd(),
    };
    checked(unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            rules.as_raw_fd(),
            LANDLOCK_BENEATH_PATH,
            &raw const beneath,
            0,
        )
    })?;
    checked(unsafe { libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) })
        .map(drop)
}

fn checked(result: c_long) -> io::Result<c_long> {
    match result < 0 {
        true => Err(io::Error::last_os_error()),
        false => Ok(result),
    }
}
