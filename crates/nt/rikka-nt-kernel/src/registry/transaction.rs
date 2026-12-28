use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_hive::Change;
use rikka_nt_shared::Mutex;

use super::{Key, KeyValue, Mount, Registry, WatchPlace};
use crate::session::Session;

#[derive(Debug, Default)]
enum State {
    #[default]
    Active,
    Committed,
    RolledBack,
}

#[derive(Debug, Default)]
struct Work {
    state: State,
    opposites: Vec<Vec<Change>>,
}

#[derive(Debug, Default)]
pub(crate) struct Transaction(Mutex<Work>);

#[derive(Clone, Debug)]
pub(crate) struct OpenKey {
    pub(crate) key: Arc<Key>,
    pub(crate) transaction: Option<Arc<Transaction>>,
    pub(crate) mount: Option<Arc<Mount>>,
    pub(crate) watch: WatchPlace,
}

impl Transaction {
    const NOT_ACTIVE: NtStatus = NtStatus(0xc019_0003);

    fn note(&self, opposite: Vec<Change>) {
        self.0.lock().opposites.push(opposite);
    }

    pub(crate) fn check_active(&self) -> Result<(), NtStatus> {
        match self.0.lock().state {
            State::Active => Ok(()),
            State::Committed | State::RolledBack => Err(Self::NOT_ACTIVE),
        }
    }

    pub(crate) fn commit(&self) -> Result<(), NtStatus> {
        self.check_active()?;
        *self.0.lock() = Work {
            state: State::Committed,
            opposites: Vec::new(),
        };
        Ok(())
    }

    pub(crate) fn roll_back(&self) -> Result<(), NtStatus> {
        self.check_active()?;
        let mut work = self.0.lock();
        work.state = State::RolledBack;
        let opposites = std::mem::take(&mut work.opposites);
        drop(work);
        let registry = &Session::current().registry;
        let mut opposites = opposites.into_iter().rev().flatten();
        opposites.try_for_each(|change| registry.record(&change))
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if !self.0.lock().opposites.is_empty()
            && let Err(status) = self.roll_back()
        {
            tracing::error!(%status, "failed to take back registry changes");
        }
    }
}

impl OpenKey {
    pub(crate) fn new(key: Arc<Key>, transaction: Option<Arc<Transaction>>) -> Self {
        let mount = Session::current().registry.mount_of(&key);
        Self {
            key,
            transaction,
            mount,
            watch: WatchPlace::default(),
        }
    }

    fn change(
        &self,
        opposite: impl FnOnce(&Key) -> Vec<Change>,
        change: impl FnOnce(&Registry) -> Result<(), NtStatus>,
    ) -> Result<(), NtStatus> {
        let registry = &Session::current().registry;
        let Some(transaction) = &self.transaction else {
            return change(registry);
        };
        transaction.check_active()?;
        let opposite = opposite(&self.key);
        change(registry)?;
        transaction.note(opposite);
        Ok(())
    }

    pub(crate) fn set_value(&self, name: String, kind: u32, data: Vec<u8>) -> Result<(), NtStatus> {
        let known = name.clone();
        self.change(
            |key| vec![former_value(key, known)],
            |registry| registry.set_value(&self.key, name, kind, data),
        )
    }

    pub(crate) fn delete_value(&self, name: String) -> Result<(), NtStatus> {
        let known = name.clone();
        self.change(
            |key| vec![former_value(key, known)],
            |registry| registry.delete_value(&self.key, name),
        )
    }

    pub(crate) fn delete(&self) -> Result<(), NtStatus> {
        self.change(
            |key| {
                let path = || key.path.clone();
                let made = Change::CreateKey {
                    path: path(),
                    is_volatile: false,
                    class: key.class().to_owned(),
                };
                let values = key.values().into_iter().map(|value| set(path(), value));
                std::iter::once(made).chain(values).collect()
            },
            |registry| registry.delete(&self.key),
        )
    }

    pub(crate) fn note_created(&self) {
        if let Some(transaction) = &self.transaction {
            let path = self.key.path.clone();
            transaction.note(vec![Change::DeleteKey { path }]);
        }
    }
}

fn set(path: String, KeyValue { name, kind, data }: KeyValue) -> Change {
    Change::SetValue {
        path,
        name,
        kind,
        data,
    }
}

fn former_value(key: &Key, name: String) -> Change {
    let path = key.path.clone();
    match key.value(&name) {
        Some(value) => set(path, value),
        None => Change::DeleteValue { path, name },
    }
}
