use std::fs;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

const PATIENCE: Duration = Duration::from_secs(10);

const OF_SYSTEM: [&str; 9] = [
    "conhost.exe",
    "ctfmon.exe",
    "dllhost.exe",
    "lsass.exe",
    "rpcss.exe",
    "services.exe",
    "spoolsv.exe",
    "svchost.exe",
    "wmiprvse.exe",
];

/// A process of Windows that runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsProcess {
    /// Its number on Linux.
    pub id: u32,
    /// The file of its program, of which Linux keeps 15 letters.
    pub name: String,
    pub is_of_system: bool,
}

fn read(id: u32) -> Option<(String, char, u32)> {
    let stat = fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
    let (start, rest) = stat.rsplit_once(')')?;
    let (_, name) = start.split_once('(')?;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let session = fields.nth(2)?.parse().ok()?;
    Some((name.to_owned(), state, session))
}

pub(crate) fn server(runtime: &Path) -> Option<u32> {
    let id = fs::read_to_string(runtime.join("server")).ok()?;
    let id = id.trim().parse().ok()?;
    let (_, _, session) = read(id)?;
    (session == id).then_some(id)
}

pub(crate) fn processes(runtime: &Path) -> Vec<WindowsProcess> {
    const ZOMBIE: char = 'Z';
    let Some(server) = server(runtime) else {
        return Vec::new();
    };
    let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
    let ids = entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
    let mut processes: Vec<_> = ids
        .filter(|id| *id != server)
        .filter_map(|id| {
            let (name, state, session) = read(id)?;
            let is_of_system = OF_SYSTEM
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known));
            (session == server && state != ZOMBIE).then_some(WindowsProcess {
                id,
                name,
                is_of_system,
            })
        })
        .collect();
    processes.sort_by_key(|process| process.id);
    processes
}

fn hold(id: u32) -> Option<OwnedFd> {
    let id = Pid::from_raw(id.try_into().ok()?)?;
    pidfd_open(id, PidfdFlags::empty()).ok()
}

fn end(process: &OwnedFd) {
    if let Err(error) = pidfd_send_signal(process, Signal::KILL) {
        tracing::debug!(%error, "failed to end process");
    }
}

pub(crate) fn end_one(runtime: &Path, id: u32) {
    if let Some(process) = hold(id)
        && processes(runtime).iter().any(|known| known.id == id)
    {
        end(&process);
    }
}

fn is_gone(process: &OwnedFd, end: Instant) -> bool {
    let left = end.saturating_duration_since(Instant::now());
    let left = Timespec::try_from(left).ok();
    let mut watched = [PollFd::new(process, PollFlags::IN)];
    rustix::io::retry_on_intr(|| poll(&mut watched, left.as_ref())).is_ok_and(|ready| ready > 0)
}

pub(crate) fn stop(runtime: &Path) {
    let Some(server) = server(runtime).and_then(hold) else {
        return;
    };
    let patience = Instant::now() + PATIENCE;
    while Instant::now() < patience {
        let mut running = processes(runtime);
        if running.is_empty() {
            break;
        }
        running.sort_by_key(|process| process.is_of_system);
        let ended: Vec<_> = running
            .iter()
            .filter_map(|process| hold(process.id))
            .inspect(end)
            .collect();
        for process in &ended {
            is_gone(process, patience);
        }
    }
    if !is_gone(&server, patience) {
        end(&server);
        is_gone(&server, Instant::now() + PATIENCE);
    }
}
