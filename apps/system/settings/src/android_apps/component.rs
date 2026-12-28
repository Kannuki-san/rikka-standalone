use std::path::PathBuf;
use std::process::Command;

use rikka_android_home::{Config, Home, Release};
use rikka_android_session::{App, Permission, Session as Android};
use rikka_app::prelude::*;
use rikka_dialog::{Chooser, ChooserResponse};
use rikka_dirs::Paths;
use rikka_open::companion;
use rikka_watch::{Reach, Watcher};

use super::google::Google;
use crate::page::Page;
use crate::pending::Pending;
use crate::session::Session;

const READING: &str = "android-apps-reading";
const WATCHING: &str = "android-apps-watching";
const OPENER: &str = "rikka-android-desk";
const PACKAGES: [&str; 4] = ["apk", "apks", "apkm", "xapk"];

/// How everything stands.
#[derive(Clone, Debug)]
pub(super) struct Reading {
    pub(super) is_installed: bool,
    pub(super) config: Config,
    pub(super) apps: Vec<App>,
}

impl Reading {
    fn take(home: &Home) -> rikka_android_home::Result<Self> {
        Ok(Self {
            is_installed: home.system(&Release::pinned()).is_some(),
            config: home.config()?,
            apps: Android::new(home.clone()).known_apps(),
        })
    }
}

/// An app whose details are shown.
#[derive(Clone, Debug)]
pub(super) struct Unfolded {
    pub(super) package: String,
    /// What it may ask for, once that is known.
    pub(super) permissions: Option<Vec<Permission>>,
}

pub(crate) struct AndroidApps {
    home: Result<Home, String>,
    reading: Option<Reading>,
    unfolded: Option<Unfolded>,
    failure: Option<String>,
    watcher: Option<Watcher>,
    pub(super) google: Google,
}

impl Page for AndroidApps {
    fn opened(&mut self, _: &Pending, _: &Session) {
        self.read();
        self.watch();
    }

    fn closed(&mut self) {
        cancel(WATCHING);
        self.watcher = None;
        self.unfolded = None;
    }
}

impl AndroidApps {
    pub(crate) fn new() -> Self {
        Self {
            home: Paths::resolve()
                .map(|paths| Home::of_person(&paths))
                .map_err(|error| error.to_string()),
            reading: None,
            unfolded: None,
            failure: None,
            watcher: None,
            google: Google::default(),
        }
    }

    pub(super) fn reading(&self) -> Option<&Reading> {
        self.reading.as_ref()
    }

    pub(super) fn unfolded(&self, package: &str) -> Option<&Unfolded> {
        let unfolded = self.unfolded.as_ref();
        unfolded.filter(|unfolded| unfolded.package == package)
    }

    pub(super) fn failure(&self) -> Option<&str> {
        match &self.home {
            Err(reason) => Some(reason),
            Ok(_) => self.failure.as_deref(),
        }
    }

    fn watch(&mut self) {
        let Ok(home) = &self.home else {
            return;
        };
        let (changed, changes) = futures_channel::mpsc::unbounded::<()>();
        let watcher = Watcher::spawn(move |_| {
            let _ = changed.unbounded_send(());
        });
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => return tracing::warn!("failed to watch Android apps: {error}"),
        };
        let folder = home.folder();
        let watched = std::fs::create_dir_all(folder)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                let watched = watcher.watch(folder, Reach::Contents);
                watched.map_err(|error| error.to_string())
            });
        if let Err(error) = watched {
            tracing::warn!(folder = %folder.display(), "failed to watch folder: {error}");
        }
        self.watcher = Some(watcher);
        stream_keyed(WATCHING, changes, |page: &mut AndroidApps, ()| page.read());
    }

    pub(super) fn read(&mut self) {
        let Ok(home) = self.home.clone() else {
            return;
        };
        spawn_blocking_keyed(
            READING,
            move || Reading::take(&home).map_err(|error| error.to_string()),
            |page: &mut AndroidApps, reading: Result<Reading, String>| match reading {
                Ok(reading) => {
                    motion::reshape();
                    page.reading = Some(reading);
                    page.ask_for_newest_google();
                }
                Err(error) => page.fail(error),
            },
        );
    }

    pub(super) fn begin(&mut self) -> Option<Home> {
        self.failure = None;
        self.home.clone().ok()
    }

    pub(super) fn fail(&mut self, error: impl ToString) {
        motion::reshape();
        self.failure = Some(error.to_string());
    }

    pub(super) fn ask<T: Send + 'static>(
        &mut self,
        ask: impl FnOnce(&Android) -> rikka_android_session::Result<T> + Send + 'static,
        then: impl Fn(&mut Self, T) + Send + 'static,
    ) {
        let Some(home) = self.begin() else {
            return;
        };
        spawn_blocking(
            move || ask(&Android::new(home)).map_err(|error| error.to_string()),
            move |page: &mut AndroidApps, answer: Result<T, String>| match answer {
                Ok(answer) => then(page, answer),
                Err(error) => page.fail(error),
            },
        );
    }

    fn open_desk(&mut self, file: Option<PathBuf>) {
        let mut opener = Command::new(companion(OPENER));
        opener.args(file);
        if let Err(error) = rikka_open::spawn_detached(&mut opener) {
            self.fail(error);
        }
    }

    pub(super) fn prepare(&mut self) {
        self.open_desk(None);
    }

    pub(super) fn choose_app(&mut self) {
        let title = tr!("settings.android-apps.apps.choose").to_string();
        let chooser = Chooser::open(title).parent(window_identifier());
        spawn_blocking(
            move || chooser.run().map_err(|error| error.to_string()),
            |page: &mut AndroidApps, picked: Result<ChooserResponse, String>| match picked {
                Ok(ChooserResponse::Files(files)) => {
                    for file in files {
                        let kind = file.extension().and_then(|kind| kind.to_str());
                        if kind.is_some_and(|kind| PACKAGES.contains(&kind)) {
                            page.open_desk(Some(file));
                        }
                    }
                }
                Ok(ChooserResponse::Cancelled) => {}
                Err(error) => page.fail(error),
            },
        );
    }

    pub(super) fn open(&mut self, package: String) {
        self.ask(move |android| android.open(&package), |_, ()| {});
    }

    pub(super) fn uninstall(&mut self, package: String) {
        self.ask(
            move |android| android.uninstall(&package),
            |page, ()| {
                page.unfolded = None;
                page.read();
            },
        );
    }

    pub(super) fn unfold(&mut self, package: String) {
        motion::reshape();
        if self.unfolded(&package).is_some() {
            self.unfolded = None;
            return;
        }
        self.unfolded = Some(Unfolded {
            package: package.clone(),
            permissions: None,
        });
        self.read_permissions(package);
    }

    fn read_permissions(&mut self, package: String) {
        let of_package = package.clone();
        self.ask(
            move |android| android.permissions(&package),
            move |page, permissions| {
                let unfolded = page.unfolded.as_mut();
                if let Some(unfolded) = unfolded.filter(|unfolded| unfolded.package == of_package) {
                    motion::reshape();
                    unfolded.permissions = Some(permissions);
                }
            },
        );
    }

    pub(super) fn grant(&mut self, package: String, permission: String, is_granted: bool) {
        let of_package = package.clone();
        self.ask(
            move |android| android.grant(&package, &permission, is_granted),
            move |page, ()| page.read_permissions(of_package.clone()),
        );
    }

    pub(super) fn start_with_desktop(&mut self, is_on: bool) {
        let Ok(home) = self.home.clone() else {
            return;
        };
        spawn_blocking(
            move || {
                let changed = home.update(|config| config.starts_with_desktop = is_on);
                changed.map_err(|error| error.to_string())
            },
            |page: &mut AndroidApps, done: Result<Config, String>| match done {
                Ok(_) => page.read(),
                Err(error) => page.fail(error),
            },
        );
    }

    pub(super) fn stop(&mut self) {
        self.ask(|android| android.stop(None), |_, ()| {});
    }
}
