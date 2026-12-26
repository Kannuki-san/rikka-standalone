use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;

use super::sync::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Side {
    Waits,
    Releases,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Self::Waits => Self::Releases,
            Self::Releases => Self::Waits,
        }
    }
}

type Place = (u64, Side);

#[derive(Debug, Default)]
pub(crate) struct KeyedEvent {
    present: Mutex<BTreeMap<Place, Vec<Arc<Event>>>>,
}

impl KeyedEvent {
    pub(crate) fn meet(&self, key: u64, side: Side) -> Result<Option<Arc<Event>>, NtStatus> {
        let mut present = self.present.lock();
        let place = (key, side.other());
        if let Some(others) = present.get_mut(&place) {
            let other = others.remove(0);
            if others.is_empty() {
                present.remove(&place);
            }
            other.set()?;
            return Ok(None);
        }
        let event = Arc::new(Event::new(false, false));
        let own = present.entry((key, side)).or_default();
        own.push(event.clone());
        Ok(Some(event))
    }

    pub(crate) fn give_up(&self, key: u64, side: Side, event: &Arc<Event>) -> bool {
        let mut present = self.present.lock();
        let Some(own) = present.get_mut(&(key, side)) else {
            return false;
        };
        let before = own.len();
        own.retain(|known| !Arc::ptr_eq(known, event));
        let was_there = own.len() < before;
        if own.is_empty() {
            present.remove(&(key, side));
        }
        was_there
    }
}
