use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_android_binder::{Binder, Caller, Result, Writer};
use rikka_android_interfaces::android::content::{
    IIntentReceiverProxy, IIntentSender, IIntentSenderServer,
};
use rikka_android_types::{Bundle, Intent, IntentTarget};
use rikka_sync::Mutex;

use crate::System;
use crate::activities::ResultTo;
use crate::activity_task_manager::{Beginning, NEW_TASK};
use crate::running_services::same_intent;
use crate::uri_grants::{PERSISTABLE, PREFIX, READ, WRITE};

const GRANTS: i32 = READ | WRITE | PERSISTABLE | PREFIX;
const PENDING_BROADCAST: i32 = 1;
const PENDING_ACTIVITY: i32 = 2;
const PENDING_SERVICE: i32 = 4;
const PENDING_FOREGROUND_SERVICE: i32 = 5;
const NO_CREATE: i32 = 1 << 29;
const CANCELS_CURRENT: i32 = 1 << 28;
const UPDATES_CURRENT: i32 = 1 << 27;
const IS_ONE_SHOT: i32 = 1 << 30;
const IS_IMMUTABLE: i32 = 1 << 26;
const STARTED: i32 = 0;
pub(crate) const CANCELED: i32 = -96;

pub(crate) struct Pending {
    pub(crate) system: Arc<System>,
    pub(crate) kind: i32,
    pub(crate) package: String,
    pub(crate) user: u32,
    pub(crate) content: Mutex<Content>,
    pub(crate) flags: i32,
    pub(crate) request: i32,
    pub(crate) result_to: Option<(Binder, Option<String>)>,
    pub(crate) is_canceled: AtomicBool,
}

#[derive(Default)]
pub(crate) struct Firing {
    pub(crate) code: i32,
    pub(crate) filling: Option<Intent>,
    pub(crate) finished: Option<Binder>,
    pub(crate) result_to: Option<ResultTo>,
    pub(crate) flags_mask: i32,
    pub(crate) flags: i32,
}

#[derive(Clone)]
pub(crate) struct Content {
    pub(crate) intents: Vec<Intent>,
    pub(crate) mime_types: Vec<String>,
}

impl Pending {
    fn is_same(&self, other: &Self) -> bool {
        const HOW_TO_GET: i32 = NO_CREATE | CANCELS_CURRENT | UPDATES_CURRENT;
        let (own, others) = (&self.content.lock().intents, &other.content.lock().intents);
        self.kind == other.kind
            && self.package == other.package
            && self.user == other.user
            && self.request == other.request
            && self.flags & !HOW_TO_GET == other.flags & !HOW_TO_GET
            && self.result_to == other.result_to
            && own.len() == others.len()
            && own
                .iter()
                .zip(others)
                .all(|(own, other)| same_intent(own, other))
    }

    pub(crate) fn describe(pending: Option<&Self>, parcel: &mut Writer) {
        const NOBODY: i32 = -1;
        parcel.optional_string(pending.map(|pending| pending.package.as_str()));
        parcel.i32(pending.map_or(NOBODY, |pending| pending.user as i32));
        parcel.bool(pending.is_some_and(|pending| pending.flags & IS_IMMUTABLE != 0));
        parcel.i32(pending.map_or(NOBODY, |pending| pending.kind));
    }

    pub(crate) fn fire(&self, firing: Firing) -> i32 {
        let Firing {
            code,
            filling,
            finished,
            result_to,
            flags_mask,
            flags,
        } = firing;
        let own_result_to = self.result_to.clone().map(|(activity, who)| ResultTo {
            activity,
            who,
            request: self.request,
        });
        let result_to = result_to.or(own_result_to);
        let was_canceled = match self.flags & IS_ONE_SHOT {
            0 => self.is_canceled.load(Ordering::Relaxed),
            _ => self.is_canceled.swap(true, Ordering::Relaxed),
        };
        if was_canceled {
            return CANCELED;
        }
        if self.flags & IS_ONE_SHOT != 0 {
            self.system
                .pending_intents
                .forget(|own| std::ptr::eq(own, self));
        }
        let caller = Caller {
            process: 0,
            user: self.user,
        };
        let Content {
            mut intents,
            mime_types,
        } = self.content.lock().clone();
        if self.flags & IS_IMMUTABLE == 0
            && let Some(last) = intents.last_mut()
        {
            if let Some(filling) = filling {
                fill_in(last, filling);
            }
            let flags_mask = flags_mask & !GRANTS;
            last.flags = last.flags & !flags_mask | flags & flags_mask;
        }
        let mut outcome = STARTED;
        for (index, intent) in intents.iter().enumerate() {
            let mime_type = mime_types.get(index).cloned();
            match self.kind {
                PENDING_ACTIVITY => {
                    let mut intent = intent.clone();
                    if result_to.is_none() {
                        intent.flags |= NEW_TASK;
                    }
                    let started = self.system.start_activity(Beginning {
                        intent,
                        mime_type,
                        caller: Some(caller),
                        result_to: result_to.clone(),
                    });
                    outcome = started.unwrap_or_else(|error| {
                        tracing::warn!(%error, "failed to start pending activity");
                        CANCELED
                    });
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
        outcome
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
    if let Some(added) = filling.extras {
        let extras = intent.extras.take().unwrap_or_default();
        intent.extras = Some(extras.with_all(&added));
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
        self.0.fire(Firing {
            code,
            filling: intent,
            finished,
            ..Firing::default()
        });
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
    pub(crate) fn forget(&self, is_meant: impl Fn(&Pending) -> bool) {
        let gone: Vec<_> = {
            let mut known = self.0.lock();
            known.extract_if(.., |(_, own)| is_meant(own)).collect()
        };
        for (_, pending) in gone {
            pending.is_canceled.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn forget_user(&self, user: u32) {
        self.forget(|pending| pending.user == user);
    }

    pub(crate) fn find(&self, sender: &Binder) -> Option<Arc<Pending>> {
        let known = self.0.lock();
        let found = known.iter().find(|(known, _)| known == sender);
        found.map(|(_, pending)| Arc::clone(pending))
    }

    pub(crate) fn get(&self, pending: Pending) -> Option<Binder> {
        let mut known = self.0.lock();
        known.retain(|(sender, _)| sender.is_shared());
        if let Some(at) = known.iter().position(|(_, other)| other.is_same(&pending)) {
            if pending.flags & CANCELS_CURRENT == 0 {
                let (sender, current) = &known[at];
                if pending.flags & UPDATES_CURRENT != 0 {
                    *current.content.lock() = pending.content.into_inner();
                }
                return Some(sender.clone());
            }
            let (_, canceled) = known.remove(at);
            canceled.is_canceled.store(true, Ordering::Relaxed);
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
            content: Mutex::new(Content {
                intents: vec![intent],
                mime_types: Vec::new(),
            }),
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
            pending.fire(Firing {
                filling,
                ..Firing::default()
            });
        }
    }
}
