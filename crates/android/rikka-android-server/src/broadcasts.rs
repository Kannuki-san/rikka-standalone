use std::sync::Arc;

use rikka_android_binder::{Binder, Caller};
use rikka_android_interfaces::android::app::IApplicationThreadProxy;
use rikka_android_interfaces::android::content::IIntentReceiverProxy;
use rikka_android_types::{ActivityInfo, Bundle, Intent, IntentFilter, Variant};

use crate::System;
use crate::app_processes::compatibility;
use crate::matching::quality;
use crate::packages::ANY_USER_GRANT;
use crate::running_services::full_name;
use crate::system::State;

const TOP: i32 = 2;

/// Somebody who hears of what happens on the device.
#[derive(Clone, Debug)]
pub(crate) struct Receiver {
    pub(crate) process: i32,
    pub(crate) user: u32,
    pub(crate) callback: Binder,
    pub(crate) filter: IntentFilter,
    pub(crate) permission: Option<String>,
    pub(crate) is_exported: bool,
}

/// An intent for a part of an app whose process is not ready yet.
#[derive(Clone, Debug)]
pub(crate) struct Waiting {
    pub(crate) process: i32,
    intent: Intent,
    info: ActivityInfo,
    sender: u32,
}

impl Waiting {
    fn deliver(self, thread: &IApplicationThreadProxy) {
        let told = thread.schedule_receiver(
            &Some(self.intent),
            &Some(self.info),
            &Some(compatibility()),
            &0,
            &None,
            &None,
            &false,
            &false,
            &0,
            &TOP,
            &(self.sender as i32),
            &None,
        );
        if let Err(error) = told {
            tracing::debug!(%error, "failed to deliver broadcast");
        }
    }
}

impl System {
    /// Tells a process that is ready now what it was started for.
    pub(crate) fn deliver_waiting(
        &self,
        state: &mut State,
        process: i32,
        thread: &IApplicationThreadProxy,
    ) {
        let all = std::mem::take(&mut state.waiting_broadcasts).into_iter();
        let (ready, others) = all.partition(|waiting| waiting.process == process);
        state.waiting_broadcasts = others;
        let ready: Vec<Waiting> = ready;
        ready.into_iter().for_each(|waiting| waiting.deliver(thread));
    }

    /// Tells an intent to everybody who listens for it.
    pub(crate) fn broadcast(
        self: &Arc<Self>,
        caller: Caller,
        intent: &Intent,
        mime_type: Option<&str>,
        extras: Option<&Bundle>,
    ) {
        let state = self.state.lock();
        for receiver in &state.receivers {
            let is_own = receiver.user == caller.user;
            let is_allowed = is_own
                || caller.user <= ANY_USER_GRANT
                || receiver.is_exported
                    && receiver
                        .permission
                        .as_deref()
                        .is_none_or(|permission| self.is_permitted(permission, caller.user));
            if !is_allowed || quality(&receiver.filter, intent, mime_type, false).is_none() {
                continue;
            }
            if let Some(package) = &intent.package {
                let process = state.processes.get(receiver.process);
                if process.is_none_or(|process| process.package() != package) {
                    continue;
                }
            }
            let callback = IIntentReceiverProxy(receiver.callback.clone());
            let told = callback.perform_receive(
                &Some(intent.clone()),
                &0,
                &None,
                &extras.cloned(),
                &false,
                &false,
                &0,
            );
            if let Err(error) = told {
                tracing::debug!(%error, "failed to deliver broadcast");
            }
        }
        drop(state);
        self.broadcast_to_manifests(caller, intent, mime_type);
    }

    fn broadcast_to_manifests(
        self: &Arc<Self>,
        caller: Caller,
        intent: &Intent,
        mime_type: Option<&str>,
    ) {
        for info in self.query_receivers(intent, mime_type) {
            let user = info.component.application.uid as u32;
            let is_explicit = intent.component.is_some() || intent.package.is_some();
            let is_told_all = is_explicit || caller.user <= ANY_USER_GRANT;
            if !is_told_all || caller.user != user && !info.component.is_exported {
                continue;
            }
            self.let_open_all(caller.user, user, intent);
            let mut state = self.state.lock();
            let name = info.component.process_name.as_deref().unwrap_or_default();
            let known = state.processes.find(name, user);
            let process = match known.map(|(number, _)| number) {
                Some(process) => process,
                None => match self.start_process(
                    &mut state,
                    name,
                    &info.component.application,
                    user,
                ) {
                    Ok(process) => process,
                    Err(error) => {
                        tracing::warn!(%error, name, "failed to start process for broadcast");
                        continue;
                    }
                },
            };
            let mut intent = intent.clone();
            intent.component = Some(full_name(&info.component));
            let waiting = Waiting {
                process,
                intent,
                info,
                sender: caller.user,
            };
            let thread = state.processes.get(process);
            match thread.and_then(|process| process.thread.clone()) {
                Some(thread) => waiting.deliver(&thread),
                None => state.waiting_broadcasts.push(waiting),
            }
            drop(state);
            self.lifetimes.look_again();
        }
    }

    /// What was last told about something that lasts, such as the battery.
    pub(crate) fn sticky_intent(&self, action: &str) -> Option<Intent> {
        const BATTERY: &str = "android.intent.action.BATTERY_CHANGED";
        const PLUGGED_IN: i32 = 1;
        const FULL: i32 = 5;
        const GOOD: i32 = 2;
        if action != BATTERY {
            return None;
        }
        let mut intent = Intent::new(BATTERY);
        intent.extras = Some(
            Bundle::new()
                .with("present", Variant::Bool(true))
                .with("level", Variant::Int(100))
                .with("scale", Variant::Int(100))
                .with("status", Variant::Int(FULL))
                .with("health", Variant::Int(GOOD))
                .with("plugged", Variant::Int(PLUGGED_IN)),
        );
        Some(intent)
    }
}

impl System {
    /// Lets apps that asked for it hear that the desktop has started.
    pub fn tell_start(self: &Arc<Self>) {
        const STARTED: [&str; 2] = [
            "android.intent.action.LOCKED_BOOT_COMPLETED",
            "android.intent.action.BOOT_COMPLETED",
        ];
        let system = Caller {
            process: Self::PROCESS,
            user: ANY_USER_GRANT,
        };
        for action in STARTED {
            self.broadcast(system, &Intent::new(action), None, None);
        }
    }
}
