use std::collections::BTreeMap;

use rikka_android_binder::Binder;
use rikka_android_interfaces::android::app::IApplicationThreadProxy;

/// A process of an app.
#[derive(Clone, Debug)]
pub(crate) struct Process {
    pub(crate) name: String,
    pub(crate) package: String,
    pub(crate) user: u32,
    /// How the app is told what to do, once it is ready.
    pub(crate) thread: Option<IApplicationThreadProxy>,
    /// The providers it has made, by authority.
    pub(crate) providers: BTreeMap<String, Binder>,
}

/// The processes of all apps by their numbers.
#[derive(Debug, Default)]
pub(crate) struct Processes(BTreeMap<i32, Process>);

impl Processes {
    pub(crate) fn add(&mut self, number: i32, process: Process) {
        self.0.insert(number, process);
    }

    pub(crate) fn remove(&mut self, number: i32) -> Option<Process> {
        self.0.remove(&number)
    }

    pub(crate) fn get(&self, number: i32) -> Option<&Process> {
        self.0.get(&number)
    }

    pub(crate) fn get_mut(&mut self, number: i32) -> Option<&mut Process> {
        self.0.get_mut(&number)
    }

    pub(crate) fn find(&self, name: &str, user: u32) -> Option<(i32, &Process)> {
        let found = self.0.iter();
        found
            .map(|(number, process)| (*number, process))
            .find(|(_, process)| process.name == name && process.user == user)
    }

    pub(crate) fn of_thread(&self, thread: &Binder) -> Option<(i32, &Process)> {
        let found = self.0.iter().map(|(number, process)| (*number, process));
        found.into_iter().find(|(_, process)| {
            process
                .thread
                .as_ref()
                .is_some_and(|known| known.0 == *thread)
        })
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = (i32, &Process)> {
        self.0.iter().map(|(number, process)| (*number, process))
    }
}
