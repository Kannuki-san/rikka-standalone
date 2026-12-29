use std::io;
use std::path::Path;

use libc::c_long;
use rikka_landlock::{Access, Landlock};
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

pub(crate) fn enter(output: &Path) -> io::Result<()> {
    let memory = Rlimit {
        current: Some(MOST_MEMORY),
        maximum: Some(MOST_MEMORY),
    };
    setrlimit(Resource::Data, memory)?;
    rustix::thread::set_no_new_privs(true)?;
    let folder = match output.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    Landlock::against_changes()
        .allow(folder, Access::Add)
        .apply()?;
    Filter::denying(DENIED_CALLS).apply()
}
