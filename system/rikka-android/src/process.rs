use std::io;
use std::os::fd::{AsFd, AsRawFd as _, BorrowedFd, FromRawFd as _, OwnedFd};

use rikka_android_root::ROOT;

use crate::{Outcome, report};

const FAILURE: u8 = 1;
const KILLED: i32 = 128;

/// A process split off from this one.
#[derive(Debug)]
pub(crate) struct Child(libc::pid_t);

/// Runs `work` in a process of its own, which ends with the code it returns.
/// This process must have one thread only.
pub(crate) fn fork(work: impl FnOnce() -> Outcome<u8>) -> io::Result<Child> {
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
            let code = work().unwrap_or_else(|error| {
                report(&*error);
                FAILURE
            });
            unsafe { libc::_exit(code.into()) }
        }
        process => Ok(Child(process)),
    }
}

fn code_of(status: i32) -> u8 {
    let code = match libc::WIFEXITED(status) {
        true => libc::WEXITSTATUS(status),
        false => KILLED + libc::WTERMSIG(status),
    };
    code as u8
}

impl Child {
    pub(crate) fn number(&self) -> i32 {
        self.0
    }

    pub(crate) fn wait(&self) -> io::Result<u8> {
        let mut status = 0;
        while unsafe { libc::waitpid(self.0, &mut status, 0) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        Ok(code_of(status))
    }
}

/// The children that have ended, with the codes they left.
pub(crate) fn ended_children() -> impl Iterator<Item = (i32, u8)> {
    std::iter::from_fn(|| {
        let mut status = 0;
        let process = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        (process > 0).then(|| (process, code_of(status)))
    })
}

/// Tells when a child has ended.
#[derive(Debug)]
pub(crate) struct ChildSignals(OwnedFd);

impl ChildSignals {
    pub(crate) fn watch() -> io::Result<Self> {
        unsafe {
            let mut signals = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            libc::sigaddset(&mut signals, libc::SIGCHLD);
            libc::pthread_sigmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut());
            match libc::signalfd(-1, &signals, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) {
                -1 => Err(io::Error::last_os_error()),
                descriptor => Ok(Self(OwnedFd::from_raw_fd(descriptor))),
            }
        }
    }

    /// Waits for a child to end or for `other` to have something to read, and
    /// tells whether it has.
    pub(crate) fn wait_or_readable(&self, other: BorrowedFd<'_>) -> io::Result<bool> {
        let mut waiting = [self.0.as_fd(), other].map(|file| libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        if unsafe { libc::poll(waiting.as_mut_ptr(), waiting.len() as _, -1) } < 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::Interrupted => Ok(false),
                _ => Err(error),
            };
        }
        let mut signal = [0_u8; size_of::<libc::signalfd_siginfo>()];
        while unsafe { libc::read(self.0.as_raw_fd(), signal.as_mut_ptr().cast(), signal.len()) }
            > 0
        {}
        Ok(waiting[1].revents != 0)
    }
}

/// Undoes what was set for this process alone, before it becomes another
/// program: its environment, blocked signals and open files.
pub(crate) fn forget_surroundings() {
    const FIRST_OWN_FILE: libc::c_uint = 3;
    let variables: Vec<_> = std::env::vars_os().map(|(name, _)| name).collect();
    unsafe {
        variables
            .into_iter()
            .for_each(|name| std::env::remove_var(name));
        let mut signals = std::mem::zeroed();
        libc::sigemptyset(&mut signals);
        libc::pthread_sigmask(libc::SIG_SETMASK, &signals, std::ptr::null_mut());
        libc::close_range(FIRST_OWN_FILE, libc::c_uint::MAX, 0);
    }
}

/// Turns this process into one of another user, who may look at its own
/// processes as if it had started them itself.
pub(crate) fn become_user(user: u32, groups: &[u32]) -> io::Result<()> {
    if user == ROOT {
        return Ok(());
    }
    let is_done = unsafe {
        libc::setgroups(groups.len(), groups.as_ptr()) == 0
            && libc::setresgid(user, user, user) == 0
            && libc::setresuid(user, user, user) == 0
            && libc::prctl(libc::PR_SET_DUMPABLE, 1) == 0
    };
    match is_done {
        true => Ok(()),
        false => Err(io::Error::last_os_error()),
    }
}
