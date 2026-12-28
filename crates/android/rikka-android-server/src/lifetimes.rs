use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rikka_sync::{Condvar, Mutex};

use crate::System;
use crate::system::State;

const THREAD: &str = "rikka-android-lifetimes";
/// How long a process stays that nobody needs, for when the person comes back.
const REST: Duration = Duration::from_secs(60);

/// Ends the processes of apps that show nothing and serve nobody.
#[derive(Debug, Default)]
pub(crate) struct Lifetimes {
    /// Whether somebody may need more or less than before.
    has_changed: Mutex<bool>,
    told: Condvar,
}

impl Lifetimes {
    /// Lets it look again at what is needed.
    pub(crate) fn look_again(&self) {
        *self.has_changed.lock() = true;
        self.told.notify_one();
    }

    /// Waits until something has changed or the time is up.
    fn wait(&self, until: Option<Instant>) {
        let mut has_changed = self.has_changed.lock();
        while !std::mem::take(&mut *has_changed) {
            let Some(until) = until else {
                has_changed = self.told.wait(has_changed);
                continue;
            };
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            has_changed = self.told.wait_timeout(has_changed, left).0;
        }
    }
}

impl State {
    /// The processes that show something or work for those that do.
    fn needed(&self) -> BTreeSet<i32> {
        let activities = self.tasks.activities().map(|activity| activity.process);
        let windows = self.windows.iter().filter(|window| window.is_visible);
        let services = self.running.iter().filter(|service| service.is_foreground);
        let starting = self
            .processes
            .all()
            .filter(|(_, process)| process.thread.is_none());
        let mut needed: BTreeSet<_> = activities
            .chain(windows.map(|window| window.process))
            .chain(services.map(|service| service.process))
            .chain(starting.map(|(number, _)| number))
            .collect();
        loop {
            let before = needed.len();
            let is_needed = |process: i32| process == System::PROCESS || needed.contains(&process);
            let bound = self.bindings.iter().filter(|binding| is_needed(binding.process));
            let serving = bound.filter_map(|binding| {
                let mut running = self.running.iter();
                let service = running.find(|service| service.token == binding.service)?;
                Some(service.process)
            });
            let providing = self.provider_uses.iter();
            let providing = providing.filter(|usage| is_needed(usage.user));
            let more: Vec<_> = serving.chain(providing.map(|usage| usage.host)).collect();
            needed.extend(more);
            if needed.len() == before {
                return needed;
            }
        }
    }
}

impl System {
    /// The number of ourselves among processes that use services.
    pub(crate) const PROCESS: i32 = 0;

    pub(crate) fn serve_lifetimes(self: &Arc<Self>) -> std::io::Result<()> {
        let lifetimes = Arc::clone(&self.lifetimes);
        let system = Arc::downgrade(self);
        let mut resting: BTreeMap<i32, Instant> = BTreeMap::new();
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                loop {
                    let next = resting.values().min().map(|since| *since + REST);
                    lifetimes.wait(next);
                    let Some(system) = system.upgrade() else {
                        return;
                    };
                    system.end_unneeded(&mut resting);
                }
            })
            .map(|_| ())
    }

    fn end_unneeded(&self, resting: &mut BTreeMap<i32, Instant>) {
        let unneeded: BTreeSet<_> = {
            let state = self.state.lock();
            let needed = state.needed();
            let all = state.processes.all().map(|(number, _)| number);
            all.filter(|number| !needed.contains(number)).collect()
        };
        resting.retain(|process, _| unneeded.contains(process));
        let now = Instant::now();
        for process in unneeded {
            let since = *resting.entry(process).or_insert(now);
            if now < since + REST {
                continue;
            }
            resting.remove(&process);
            tracing::info!(process, "nobody needs process any more");
            if let Err(error) = self.keeper.kill(process) {
                tracing::debug!(%error, process, "process is gone already");
            }
        }
    }

    /// Whether apps run, or want to be woken later.
    pub fn is_needed(&self) -> bool {
        let has_processes = self.state.lock().processes.all().next().is_some();
        has_processes || self.alarms.has_any() || self.jobs.are_running() || self.drawing.lock().is_some()
    }
}
