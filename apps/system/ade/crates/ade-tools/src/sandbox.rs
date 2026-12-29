use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use rikka_seccomp::Filter;
use rikka_shipped::Shipped;
use rustix::fs::{MemfdFlags, memfd_create};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::{Resource, Rlimit, setrlimit};
use tokio::process::Command;

use crate::unseen;

const SHIPPED: Shipped = Shipped {
    variable: "RIKKA_SANDBOX_PATH",
    installed: "lib/rikka-sandbox",
};
const LAUNCHER: &str = "bwrap";
const SHELL: &str = "bash";
const STORE: &str = "/nix/store";
const FONTS: &str = "/etc/fonts";
const AGENT_FOLDER: &str = ".rikka";
const MOST_MEMORY: u64 = 4 << 30;
const DENIED_CALLS: [libc::c_long; 5] = [
    libc::SYS_symlink,
    libc::SYS_symlinkat,
    libc::SYS_mknod,
    libc::SYS_mknodat,
    libc::SYS_io_uring_setup,
];

/// Runs commands that see only one folder and the shipped programs: no network, no home, no
/// session and none of ADE's environment.
///
/// They cannot make links or special files either: ADE's own file tools work in the folder from
/// outside the sandbox, and a link would lead them out of it.
#[derive(Clone, Debug)]
pub struct Sandbox {
    programs: PathBuf,
}

impl Sandbox {
    /// The sandbox around the programs ADE ships, or `None` where they are missing.
    #[must_use]
    pub fn shipped() -> Option<Sandbox> {
        Some(Sandbox::with_programs(SHIPPED.folder()?))
    }

    /// The sandbox around the programs in `folder`, its launcher among them.
    #[must_use]
    pub fn with_programs(folder: impl Into<PathBuf>) -> Sandbox {
        Sandbox {
            programs: folder.into(),
        }
    }

    pub(crate) fn shell(&self, folder: &Path) -> io::Result<Command> {
        unseen::make(&folder.join(unseen::TEMPORARY))?;
        let programs = self.programs.canonicalize()?;
        let kept = folder.join(AGENT_FOLDER);

        let mut command = Command::new(programs.join(LAUNCHER));
        command
            .args(["--unshare-all", "--unshare-user", "--disable-userns"])
            .args(["--die-with-parent", "--new-session", "--clearenv"])
            .args(["--hostname", "chat"])
            .args(["--ro-bind", STORE, STORE])
            .args(["--ro-bind-try", FONTS, FONTS])
            .args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
        for (program, at) in [("bash", "/bin/sh"), ("env", "/usr/bin/env")] {
            command.arg("--symlink").arg(programs.join(program)).arg(at);
        }
        command.arg("--bind").args([folder, folder]);
        command.arg("--ro-bind").args([&kept, &kept]);
        command.arg("--chdir").arg(folder);
        let variables: [(&str, &OsStr); 6] = [
            ("PATH", programs.as_os_str()),
            ("HOME", folder.as_os_str()),
            ("TMPDIR", OsStr::new("/tmp")),
            ("MPLCONFIGDIR", OsStr::new("/tmp")),
            ("LANG", OsStr::new("C.UTF-8")),
            ("TERM", OsStr::new("dumb")),
        ];
        for (name, value) in variables {
            command.arg("--setenv").arg(name).arg(value);
        }
        let filter = filter()?;
        command.arg("--seccomp").arg(filter.as_raw_fd().to_string());
        command.arg("--").arg(programs.join(SHELL));

        let memory = Rlimit {
            current: Some(MOST_MEMORY),
            maximum: Some(MOST_MEMORY),
        };
        unsafe {
            command.pre_exec(move || {
                fcntl_setfd(&filter, FdFlags::empty())?;
                Ok(setrlimit(Resource::Data, memory)?)
            });
        }
        Ok(command)
    }
}

fn filter() -> io::Result<File> {
    let mut file = File::from(memfd_create("sandbox-filter", MemfdFlags::CLOEXEC)?);
    file.write_all(&Filter::denying(&DENIED_CALLS).to_bytes())?;
    file.rewind()?;
    Ok(file)
}
