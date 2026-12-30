use rikka_sync::Mutex;
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::process::Child;

static LIVE: Mutex<Live> = Mutex::new(Live {
    leaders: Vec::new(),
    is_closed: false,
});

struct Live {
    leaders: Vec<Pid>,
    is_closed: bool,
}

/// Kills every command still running and any that starts later, for an app about to exit.
pub fn end_commands() {
    let mut live = LIVE.lock();
    live.is_closed = true;
    for leader in &live.leaders {
        kill(*leader);
    }
}

pub(crate) struct ProcessGroup(Pid);

impl ProcessGroup {
    pub(crate) fn led_by(child: &Child) -> Option<ProcessGroup> {
        let leader = child
            .id()
            .and_then(|leader| i32::try_from(leader).ok())
            .and_then(Pid::from_raw)?;
        let mut live = LIVE.lock();
        live.leaders.push(leader);
        if live.is_closed {
            kill(leader);
        }
        Some(ProcessGroup(leader))
    }

    pub(crate) fn kill(&self) {
        kill(self.0);
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        LIVE.lock().leaders.retain(|leader| *leader != self.0);
    }
}

pub(crate) struct KillGroupOnDrop(Option<ProcessGroup>);

impl KillGroupOnDrop {
    pub(crate) fn new(child: &Child) -> KillGroupOnDrop {
        KillGroupOnDrop(ProcessGroup::led_by(child))
    }

    pub(crate) fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for KillGroupOnDrop {
    fn drop(&mut self) {
        if let Some(group) = self.0.take() {
            group.kill();
        }
    }
}

fn kill(leader: Pid) {
    if let Err(error) = kill_process_group(leader, Signal::KILL)
        && error != Errno::SRCH
    {
        tracing::warn!("failed to kill a command: {error}");
    }
}
