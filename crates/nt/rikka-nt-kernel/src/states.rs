use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;

use crate::objects::{Event, Object};
use crate::security::unique_id;
use crate::session::Session;

const NAME_KEY: u64 = 0x41c6_4e6d_a3bc_0074;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Everyone,
    Session,
    User,
    Process,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Instance {
    Everyone,
    Session(u32),
    User(Vec<u8>),
    Process(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct StateName(pub(crate) u64);

impl StateName {
    pub(crate) fn new(lifetime: u32, scope: u32, is_persistent: bool) -> Self {
        const VERSION: u64 = 1;
        let plain = VERSION
            | u64::from(lifetime & 0x3) << 4
            | u64::from(scope & 0xf) << 6
            | u64::from(is_persistent) << 10
            | unique_id() << 11;
        Self(plain ^ NAME_KEY)
    }

    pub(crate) fn of_setting(number: u64) -> Self {
        const VERSION: u64 = 1;
        Self((VERSION | number << 11) ^ NAME_KEY)
    }

    fn store(self) -> Option<&'static str> {
        const WELL_KNOWN: u64 = 0;
        const PERMANENT: u64 = 1;
        const IS_PERSISTENT: u64 = 1 << 10;
        let plain = self.0 ^ NAME_KEY;
        if plain & IS_PERSISTENT == 0 || self.scope() != Scope::Everyone {
            return None;
        }
        match plain >> 4 & 0x3 {
            WELL_KNOWN => {
                Some("\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Notifications\\Data")
            }
            PERMANENT => Some(
                "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Notifications\\Data",
            ),
            _ => None,
        }
    }

    pub(crate) fn scope(self) -> Scope {
        match (self.0 ^ NAME_KEY) >> 6 & 0xf {
            1 => Scope::Session,
            2 => Scope::User,
            3 => Scope::Process,
            _ => Scope::Everyone,
        }
    }
}

impl std::fmt::Display for StateName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:016X}", self.0)
    }
}

pub(crate) type StateKey = (StateName, Instance);

#[derive(Clone, Debug, Default)]
pub(crate) struct Published {
    pub(crate) stamp: u32,
    pub(crate) data: Vec<u8>,
}

impl Published {
    fn stored(name: StateName) -> Option<Self> {
        let store = name.store()?;
        let key = Session::current().registry.open(None, store).ok()?;
        let value = key.value(&name.to_string())?;
        let (stamp, data) = value.data.split_first_chunk()?;
        Some(Self {
            stamp: u32::from_le_bytes(*stamp),
            data: data.to_vec(),
        })
    }

    fn store(&self, name: StateName) -> Result<(), NtStatus> {
        const BINARY: u32 = 3;
        let Some(store) = name.store() else {
            return Ok(());
        };
        let registry = &Session::current().registry;
        let (above, _) = store
            .rsplit_once('\\')
            .ok_or(NtStatus::OBJECT_NAME_INVALID)?;
        registry.create(None, above, false, "")?;
        let (key, _) = registry.create(None, store, false, "")?;
        let data = [&self.stamp.to_le_bytes(), self.data.as_slice()].concat();
        registry.set_value(&key, name.to_string(), BINARY, data)
    }
}

#[derive(Debug)]
struct Subscription {
    id: u64,
    key: StateKey,
    seen: u32,
}

#[derive(Debug, Default)]
struct Subscriber {
    event: Option<Arc<Object>>,
    subscriptions: Vec<Subscription>,
}

fn wake(event: &Arc<Object>) {
    if let Err(status) = event.expect::<Event>().and_then(Event::set) {
        tracing::debug!(%status, "failed to tell of a state");
    }
}

#[derive(Debug)]
pub(crate) struct Notice {
    pub(crate) subscription: u64,
    pub(crate) name: StateName,
    pub(crate) state: Published,
}

#[derive(Debug, Default)]
struct Known {
    states: BTreeMap<StateKey, Option<Published>>,
    subscribers: BTreeMap<u32, Subscriber>,
}

impl Known {
    fn state(&mut self, key: &StateKey) -> &mut Option<Published> {
        self.states
            .entry(key.clone())
            .or_insert_with(|| Published::stored(key.0))
    }
}

#[derive(Debug, Default)]
pub(crate) struct States(Mutex<Known>);

impl States {
    pub(crate) fn published(&self, key: &StateKey) -> Published {
        self.0.lock().state(key).clone().unwrap_or_default()
    }

    pub(crate) fn is_published(&self, key: &StateKey) -> bool {
        self.0.lock().state(key).is_some()
    }

    pub(crate) fn has_subscribers(&self, key: &StateKey) -> bool {
        let known = self.0.lock();
        let mut subscriptions = known
            .subscribers
            .values()
            .flat_map(|subscriber| &subscriber.subscriptions);
        subscriptions.any(|subscription| subscription.key == *key)
    }

    pub(crate) fn publish(
        &self,
        key: StateKey,
        data: Vec<u8>,
        expected: Option<u32>,
    ) -> Result<(), NtStatus> {
        let mut known = self.0.lock();
        let state = known.state(&key).get_or_insert_default();
        if expected.is_some_and(|stamp| stamp != state.stamp) {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        state.stamp += 1;
        state.data = data;
        let state = state.clone();
        let told: Vec<_> = known
            .subscribers
            .values()
            .filter(|subscriber| {
                let mut wanted = subscriber.subscriptions.iter();
                wanted.any(|subscription| subscription.key == key)
            })
            .filter_map(|subscriber| subscriber.event.clone())
            .collect();
        drop(known);
        told.iter().for_each(wake);
        if let Err(status) = state.store(key.0) {
            tracing::warn!(%status, "failed to keep state");
        }
        Ok(())
    }

    pub(crate) fn delete(&self, key: &StateKey) {
        *self.0.lock().state(key) = None;
        if let Some(store) = key.0.store() {
            let registry = &Session::current().registry;
            let key_of_store = registry.open(None, store);
            let _ = key_of_store.and_then(|known| registry.delete_value(&known, key.0.to_string()));
        }
    }

    pub(crate) fn subscribe(&self, process: u32, key: StateKey, seen: u32) -> u64 {
        let id = unique_id();
        let mut known = self.0.lock();
        let is_behind = known
            .state(&key)
            .as_ref()
            .is_some_and(|state| state.stamp != seen);
        let subscriber = known.subscribers.entry(process).or_default();
        subscriber.subscriptions.retain(|known| known.key != key);
        subscriber
            .subscriptions
            .push(Subscription { id, key, seen });
        let told = subscriber.event.clone().filter(|_| is_behind);
        drop(known);
        if let Some(event) = told {
            wake(&event);
        }
        id
    }

    pub(crate) fn unsubscribe(&self, process: u32, key: &StateKey) {
        if let Some(subscriber) = self.0.lock().subscribers.get_mut(&process) {
            subscriber.subscriptions.retain(|known| known.key != *key);
        }
    }

    pub(crate) fn tell_through(&self, process: u32, event: Arc<Object>) {
        let mut known = self.0.lock();
        known.subscribers.entry(process).or_default().event = Some(event);
    }

    pub(crate) fn redeliver(&self, process: u32, subscription: u64) {
        let mut known = self.0.lock();
        if let Some(subscriber) = known.subscribers.get_mut(&process) {
            for known in &mut subscriber.subscriptions {
                if known.id == subscription {
                    known.seen = known.seen.wrapping_sub(1);
                }
            }
        }
    }

    pub(crate) fn next(&self, process: u32) -> Option<Notice> {
        let mut known = self.0.lock();
        let Known {
            states,
            subscribers,
        } = &mut *known;
        let subscriber = subscribers.get_mut(&process)?;
        subscriber.subscriptions.iter_mut().find_map(|wanted| {
            let state = states.get(&wanted.key)?.as_ref()?;
            if state.stamp == wanted.seen {
                return None;
            }
            wanted.seen = state.stamp;
            Some(Notice {
                subscription: wanted.id,
                name: wanted.key.0,
                state: state.clone(),
            })
        })
    }

    pub(crate) fn forget(&self, process: u32) {
        self.0.lock().subscribers.remove(&process);
    }
}
