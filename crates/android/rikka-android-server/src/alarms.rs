use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::app::{
    IAlarmCompleteListener, IAlarmCompleteListenerServer, IAlarmListenerProxy, IAlarmManager,
};
use rikka_android_types::{AlarmClock, Bundle, Intent, IntentTarget, Variant, WorkSource};
use rikka_sync::{Condvar, Mutex};
use rustix::time::{ClockId, clock_gettime};

use crate::System;

const THREAD: &str = "rikka-android-alarms";
const COUNT_EXTRA: &str = "android.intent.extra.ALARM_COUNT";
/// Kinds of alarms that count the time since the machine was started.
const ELAPSED_KINDS: [i32; 2] = [2, 3];
/// How long one may sleep before a changed clock would be noticed.
const LONGEST_SLEEP: Duration = Duration::from_secs(60);

fn milliseconds(clock: ClockId) -> i64 {
    let time = clock_gettime(clock);
    time.tv_sec * 1000 + time.tv_nsec / 1_000_000
}

/// Whom an alarm wakes.
#[derive(Clone, Debug, PartialEq)]
enum Woken {
    Sender(Binder),
    Listener(Binder),
}

#[derive(Clone, Debug)]
struct Alarm {
    process: i32,
    user: u32,
    woken: Woken,
    clock: ClockId,
    time: i64,
    /// The time between two, for one that comes back.
    interval: i64,
    is_shown: bool,
}

impl Alarm {
    fn rest(&self) -> i64 {
        self.time - milliseconds(self.clock)
    }
}

/// What apps want to be woken for.
#[derive(Debug, Default)]
pub(crate) struct Alarms {
    alarms: Mutex<Vec<Alarm>>,
    changed: Condvar,
}

impl Alarms {
    fn set(&self, alarm: Alarm) {
        let mut alarms = self.alarms.lock();
        alarms.retain(|known| known.woken != alarm.woken);
        alarms.push(alarm);
        self.changed.notify_all();
    }

    fn remove(&self, is_meant: impl Fn(&Alarm) -> bool) {
        self.alarms.lock().retain(|alarm| !is_meant(alarm));
    }

    /// Forgets the alarms that only a process that has ended could hear.
    pub(crate) fn forget_process(&self, process: i32) {
        self.remove(|alarm| alarm.process == process && matches!(alarm.woken, Woken::Listener(_)));
    }

    /// Whether an app waits for an alarm that outlives its process.
    pub(crate) fn has_any(&self) -> bool {
        self.alarms
            .lock()
            .iter()
            .any(|alarm| matches!(alarm.woken, Woken::Sender(_)))
    }

    /// Waits until alarms are due, and takes them.
    fn take_due(&self) -> Vec<Alarm> {
        let mut alarms = self.alarms.lock();
        loop {
            let mut due = Vec::new();
            alarms.retain_mut(|alarm| {
                if alarm.rest() > 0 {
                    return true;
                }
                due.push(alarm.clone());
                if alarm.interval > 0 {
                    let missed = -alarm.rest() / alarm.interval;
                    alarm.time += (missed + 1) * alarm.interval;
                }
                alarm.interval > 0
            });
            if !due.is_empty() {
                return due;
            }
            let rest = alarms.iter().map(Alarm::rest).min();
            alarms = match rest {
                Some(rest) => {
                    let rest = Duration::from_millis(rest.max(1) as u64).min(LONGEST_SLEEP);
                    self.changed.wait_timeout(alarms, rest).0
                }
                None => self.changed.wait(alarms),
            };
        }
    }
}

struct Completed;

impl IAlarmCompleteListener for Completed {
    fn alarm_complete(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }
}

fn wake(system: &System, alarm: Alarm) {
    match alarm.woken {
        Woken::Sender(sender) => {
            let mut filling = Intent::default();
            filling.extras = Some(Bundle::new().with(COUNT_EXTRA, Variant::Int(1)));
            system.send_pending(&sender, Some(filling));
        }
        Woken::Listener(listener) => {
            let completed = Binder::new(IAlarmCompleteListenerServer(Completed));
            if let Err(error) = IAlarmListenerProxy(listener).do_alarm(&Some(completed)) {
                tracing::debug!(%error, "app hears no alarm");
            }
        }
    }
}

impl System {
    pub(crate) fn serve_alarms(self: &Arc<Self>) -> std::io::Result<()> {
        let alarms = Arc::clone(&self.alarms);
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                loop {
                    let due = alarms.take_due();
                    let Some(system) = Weak::upgrade(&system) else {
                        return;
                    };
                    due.into_iter().for_each(|alarm| wake(&system, alarm));
                }
            })?;
        Ok(())
    }
}

pub(crate) struct AlarmManager(pub(crate) Arc<System>);

fn woken(operation: Option<IntentTarget>, listener: Option<Binder>) -> Option<Woken> {
    let sender = operation
        .and_then(|operation| operation.sender)
        .map(Woken::Sender);
    sender.or_else(|| listener.map(Woken::Listener))
}

impl IAlarmManager for AlarmManager {
    fn set(
        &self,
        caller: Caller,
        _: Option<String>,
        kind: i32,
        time: i64,
        _: i64,
        interval: i64,
        _: i32,
        operation: Option<IntentTarget>,
        listener: Option<Binder>,
        _: Option<String>,
        _: Option<WorkSource>,
        clock: Option<AlarmClock>,
    ) -> Result<()> {
        if let Some(woken) = woken(operation, listener) {
            self.0.alarms.set(Alarm {
                process: caller.process,
                user: caller.user,
                woken,
                clock: match ELAPSED_KINDS.contains(&kind) {
                    true => ClockId::Boottime,
                    false => ClockId::Realtime,
                },
                time,
                interval,
                is_shown: clock.is_some(),
            });
        }
        Ok(())
    }

    fn remove(
        &self,
        _: Caller,
        operation: Option<IntentTarget>,
        listener: Option<Binder>,
    ) -> Result<()> {
        if let Some(woken) = woken(operation, listener) {
            self.0.alarms.remove(|alarm| alarm.woken == woken);
        }
        Ok(())
    }

    fn remove_all(&self, caller: Caller, _: Option<String>) -> Result<()> {
        self.0.alarms.remove(|alarm| alarm.user == caller.user);
        Ok(())
    }

    fn get_next_alarm_clock(&self, _: Caller, _: i32) -> Result<Option<AlarmClock>> {
        let alarms = self.0.alarms.alarms.lock();
        let shown = alarms
            .iter()
            .filter(|alarm| alarm.is_shown)
            .map(|alarm| alarm.time);
        Ok(shown.min().map(|time| AlarmClock { time }))
    }

    fn can_schedule_exact_alarms(&self, _: Caller, _: Option<String>) -> Result<bool> {
        Ok(true)
    }

    fn has_schedule_exact_alarm(&self, _: Caller, _: Option<String>, _: i32) -> Result<bool> {
        Ok(true)
    }
}
