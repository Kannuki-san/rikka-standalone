use std::sync::Arc;

use rikka_android_binder::{Binder, Caller};
use rikka_android_interfaces::android::content::IIntentReceiverProxy;
use rikka_android_types::{Bundle, Intent, IntentFilter, Variant};

use crate::System;
use crate::app_processes::compatibility;
use crate::matching::quality;
use crate::packages::ANY_USER_GRANT;
use crate::running_services::full_name;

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

impl System {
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
                if process.is_none_or(|process| process.package != *package) {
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
            if !is_explicit || caller.user != user && !info.component.is_exported {
                continue;
            }
            let state = self.state.lock();
            let process = info.component.process_name.as_deref().unwrap_or_default();
            let Some((_, process)) = state.processes.find(process, user) else {
                continue;
            };
            let Some(thread) = &process.thread else {
                continue;
            };
            let mut intent = intent.clone();
            intent.component = Some(full_name(&info.component));
            let told = thread.schedule_receiver(
                &Some(intent),
                &Some(info),
                &Some(compatibility()),
                &0,
                &None,
                &None,
                &false,
                &false,
                &0,
                &TOP,
                &(caller.user as i32),
                &None,
            );
            if let Err(error) = told {
                tracing::debug!(%error, "failed to deliver broadcast");
            }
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
