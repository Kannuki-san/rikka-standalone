use std::collections::BTreeMap;

use rikka_android_binder::Binder;
use rikka_android_interfaces::android::app::IApplicationThreadProxy;
use rikka_android_root::ISOLATED_START;
use rikka_android_types::ApplicationInfo;

/// A process of an app.
#[derive(Clone, Debug)]
pub(crate) struct Process {
    pub(crate) name: String,
    /// The app it runs, with the changes that hold for this process.
    pub(crate) application: ApplicationInfo,
    pub(crate) user: u32,
    /// How the app is told what to do, once it is ready.
    pub(crate) thread: Option<IApplicationThreadProxy>,
    /// The providers it has made, by authority.
    pub(crate) providers: BTreeMap<String, Binder>,
}

impl Process {
    pub(crate) fn package(&self) -> &str {
        let package = self.application.item.package_name.as_deref();
        package.unwrap_or_default()
    }

    /// Whether it runs apart from its app, which it may not even see the files of.
    pub(crate) fn is_isolated(&self) -> bool {
        self.user >= ISOLATED_START
    }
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
