use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::content::{
    IIntentReceiverProxy, IIntentSender, IIntentSenderServer,
};
use rikka_android_types::{Bundle, Intent, IntentTarget};
use rikka_sync::Mutex;

use crate::System;
use crate::activity_task_manager::Beginning;
use crate::running_services::same_intent;

const PENDING_BROADCAST: i32 = 1;
const PENDING_ACTIVITY: i32 = 2;
const PENDING_SERVICE: i32 = 4;
const PENDING_FOREGROUND_SERVICE: i32 = 5;
const NO_CREATE: i32 = 1 << 29;
const CANCELS_CURRENT: i32 = 1 << 28;
const UPDATES_CURRENT: i32 = 1 << 27;
const IS_ONE_SHOT: i32 = 1 << 30;
const IS_IMMUTABLE: i32 = 1 << 26;

pub(crate) struct Pending {
    pub(crate) system: Arc<System>,
    pub(crate) kind: i32,
    pub(crate) package: String,
    pub(crate) user: u32,
    pub(crate) intents: Vec<Intent>,
    pub(crate) mime_types: Vec<String>,
    pub(crate) flags: i32,
    pub(crate) request: i32,
    pub(crate) result_to: Option<(Binder, Option<String>)>,
    pub(crate) is_canceled: AtomicBool,
}

impl Pending {
    pub(crate) fn fire(&self, code: i32, filling: Option<Intent>, finished: Option<Binder>) -> i32 {
        const CANCELED: i32 = -96;
        let was_canceled = match self.flags & IS_ONE_SHOT {
            0 => self.is_canceled.load(Ordering::Relaxed),
            _ => self.is_canceled.swap(true, Ordering::Relaxed),
        };
        if was_canceled {
            return CANCELED;
        }
        let caller = Caller {
            process: 0,
            user: self.user,
        };
        let mut intents = self.intents.clone();
        if let (Some(last), Some(filling)) = (intents.last_mut(), filling)
            && self.flags & IS_IMMUTABLE == 0
        {
            fill_in(last, filling);
        }
        for (index, intent) in intents.iter().enumerate() {
            let mime_type = self.mime_types.get(index).cloned();
            match self.kind {
                PENDING_ACTIVITY => {
                    let mut intent = intent.clone();
                    if self.result_to.is_none() {
                        intent.flags |= 0x1000_0000;
                    }
                    let started = self.system.start_activity(Beginning {
                        intent,
                        mime_type,
                        caller: Some(caller),
                        result_to: self.result_to.clone().map(|(activity, who)| {
                            crate::activities::ResultTo {
                                activity,
                                who,
                                request: self.request,
                            }
                        }),
                    });
                    if let Err(error) = started {
                        tracing::warn!(%error, "failed to start pending activity");
                    }
                }
                PENDING_BROADCAST => {
                    self.system
                        .broadcast(caller, intent, mime_type.as_deref(), None);
                }
                PENDING_SERVICE | PENDING_FOREGROUND_SERVICE => {
                    let started =
                        self.system
                            .start_service(caller, intent.clone(), mime_type.as_deref());
                    if let Err(error) = started {
                        tracing::warn!(%error, "failed to start pending service");
                    }
                }
                kind => tracing::warn!(kind, "unknown kind of pending intent"),
            }
        }
        if let Some(finished) = finished {
            let _ = IIntentReceiverProxy(finished).perform_receive(
                &intents.last().cloned(),
                &code,
                &None,
                &None,
                &false,
                &false,
                &0,
            );
        }
        0
    }
}

fn fill_in(intent: &mut Intent, filling: Intent) {
    intent.action = intent.action.take().or(filling.action);
    if intent.data.is_none() && intent.mime_type.is_none() {
        intent.data = filling.data;
        intent.mime_type = filling.mime_type;
    }
    if intent.categories.is_empty() {
        intent.categories = filling.categories;
    }
    intent.package = intent.package.take().or(filling.package);
    intent.clip = intent.clip.take().or(filling.clip);
    intent.flags |= filling.flags;
    let added = filling
        .extras
        .and_then(|extras| extras.values().ok())
        .unwrap_or_default();
    for (name, value) in added {
        let extras = intent.extras.take().unwrap_or_default();
        intent.extras = Some(extras.with(name, value));
    }
}

struct Sender(Arc<Pending>);

impl IIntentSender for Sender {
    fn send(
        &self,
        _: Caller,
        code: i32,
        intent: Option<Intent>,
        _: Option<String>,
        _: Option<Binder>,
        finished: Option<Binder>,
        _: Option<String>,
        _: Option<Bundle>,
    ) -> Result<()> {
        self.0.fire(code, intent, finished);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct PendingIntents(Mutex<Vec<(Binder, Arc<Pending>)>>);

impl std::fmt::Debug for PendingIntents {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PendingIntents")
            .finish_non_exhaustive()
    }
}

impl PendingIntents {
    pub(crate) fn find(&self, sender: &Binder) -> Option<Arc<Pending>> {
        let known = self.0.lock();
        let found = known.iter().find(|(known, _)| known == sender);
        found.map(|(_, pending)| Arc::clone(pending))
    }

    pub(crate) fn get(&self, pending: Pending) -> Option<Binder> {
        let mut known = self.0.lock();
        let at = known.iter().position(|(_, other)| {
            other.kind == pending.kind
                && other.package == pending.package
                && other.request == pending.request
                && !other.is_canceled.load(Ordering::Relaxed)
                && other.intents.len() == pending.intents.len()
                && other
                    .intents
                    .iter()
                    .zip(&pending.intents)
                    .all(|(one, other)| same_intent(one, other))
        });
        if let Some(at) = at {
            if pending.flags & (CANCELS_CURRENT | UPDATES_CURRENT) == 0 {
                return Some(known[at].0.clone());
            }
            if pending.flags & CANCELS_CURRENT != 0 {
                known[at].1.is_canceled.store(true, Ordering::Relaxed);
            }
            known.remove(at);
        }
        if pending.flags & NO_CREATE != 0 {
            return None;
        }
        let pending = Arc::new(pending);
        let sender = Binder::new(IIntentSenderServer(Sender(Arc::clone(&pending))));
        known.push((sender.clone(), pending));
        Some(sender)
    }
}

impl System {
    pub(crate) fn pending_activity(
        self: &Arc<Self>,
        package: &str,
        user: u32,
        intent: Intent,
    ) -> Option<IntentTarget> {
        let sender = self.pending_intents.get(Pending {
            system: Arc::clone(self),
            kind: PENDING_ACTIVITY,
            package: package.to_owned(),
            user,
            intents: vec![intent],
            mime_types: Vec::new(),
            flags: UPDATES_CURRENT | IS_IMMUTABLE,
            request: 0,
            result_to: None,
            is_canceled: AtomicBool::new(false),
        })?;
        Some(IntentTarget {
            sender: Some(sender),
        })
    }

    pub(crate) fn send_pending(&self, sender: &Binder, filling: Option<Intent>) {
        if let Some(pending) = self.pending_intents.find(sender) {
            pending.fire(0, filling, None);
        }
    }
}
