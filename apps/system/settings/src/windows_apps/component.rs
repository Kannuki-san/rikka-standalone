use std::collections::VecDeque;
use std::sync::Arc;

use rikka_app::prelude::*;
use rikka_dialog::{Chooser, ChooserResponse};
use rikka_nt_home::{Config, IconChoice, Program, ProgramSettings, Settings, program_name};
use rikka_nt_launch::{Invocation, Launcher, Purpose};
use rikka_open::companion;
use rikka_watch::{Reach, Watcher};

use super::pane::Pane;
use super::reading::Reading;
use crate::page::Page;
use crate::pending::Pending;
use crate::session::Session;

const READING: &str = "windows-apps-reading";
const WATCHING: &str = "windows-apps-watching";
const OPENER: &str = "rikka-windows";

#[derive(Default)]
pub(super) struct Form {
    pub(super) name: TextDocument,
    pub(super) value: TextDocument,
}

type Work = dyn FnOnce(&Launcher) -> rikka_nt_launch::Result<()> + Send;

struct Write {
    work: Box<Work>,
    then: fn(&mut WindowsApps),
}

pub(crate) struct WindowsApps {
    launcher: Result<Arc<Launcher>, String>,
    writes: VecDeque<Write>,
    is_writing: bool,
    reading: Option<Reading>,
    pane: Pane,
    unfolded: Option<String>,
    form: Form,
    is_resetting: bool,
    asks_to_reset: bool,
    failure: Option<String>,
    watcher: Option<Watcher>,
}

impl Page for WindowsApps {
    fn opened(&mut self, _: &Pending, _: &Session) {
        self.read();
        self.watch();
    }

    fn closed(&mut self) {
        cancel(WATCHING);
        self.watcher = None;
        self.asks_to_reset = false;
    }
}

impl WindowsApps {
    pub(crate) fn new() -> Self {
        Self {
            launcher: Launcher::new()
                .map(Arc::new)
                .map_err(|error| error.to_string()),
            writes: VecDeque::new(),
            is_writing: false,
            reading: None,
            pane: Pane::default(),
            unfolded: None,
            form: Form::default(),
            is_resetting: false,
            asks_to_reset: false,
            failure: None,
            watcher: None,
        }
    }

    pub(super) fn reading(&self) -> Option<&Reading> {
        self.reading.as_ref()
    }

    pub(super) fn pane(&self) -> Pane {
        self.pane
    }

    pub(super) fn form(&self) -> &Form {
        &self.form
    }

    pub(super) fn is_resetting(&self) -> bool {
        self.is_resetting
    }

    pub(super) fn asks_to_reset(&self) -> bool {
        self.asks_to_reset
    }

    pub(super) fn is_unfolded(&self, program: &str) -> bool {
        self.unfolded.as_deref() == Some(program)
    }

    pub(super) fn failure(&self) -> Option<&str> {
        match &self.launcher {
            Err(reason) => Some(reason),
            Ok(_) => self.failure.as_deref(),
        }
    }

    pub(super) fn is_running(&self, purpose: &Purpose) -> bool {
        let runs = self.reading.iter().flat_map(|reading| &reading.runs);
        runs.into_iter().any(|run| run.purpose == *purpose)
    }

    fn watch(&mut self) {
        let Ok(launcher) = &self.launcher else {
            return;
        };
        let (changed, changes) = futures_channel::mpsc::unbounded::<()>();
        let watcher = Watcher::spawn(move |_| {
            let _ = changed.unbounded_send(());
        });
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => return tracing::warn!("failed to watch Windows programs: {error}"),
        };
        for folder in [launcher.home().folder(), launcher.runs().folder()] {
            let watched = std::fs::create_dir_all(folder)
                .map_err(|error| error.to_string())
                .and_then(|()| {
                    let watched = watcher.watch(folder, Reach::Contents);
                    watched.map_err(|error| error.to_string())
                });
            if let Err(error) = watched {
                tracing::warn!(folder = %folder.display(), "failed to watch folder: {error}");
            }
        }
        self.watcher = Some(watcher);
        stream_keyed(WATCHING, changes, |page: &mut WindowsApps, ()| page.read());
    }

    fn read(&mut self) {
        let Ok(launcher) = self.launcher.clone() else {
            return;
        };
        spawn_blocking_keyed(
            READING,
            move || Reading::take(&launcher).map_err(|error| error.to_string()),
            |page: &mut WindowsApps, reading: Result<Reading, String>| match reading {
                Ok(reading) => {
                    motion::reshape();
                    page.reading = Some(reading);
                }
                Err(error) => page.fail(error),
            },
        );
    }

    fn fail(&mut self, error: impl ToString) {
        motion::reshape();
        self.failure = Some(error.to_string());
    }

    pub(super) fn show(&mut self, pane: Pane) {
        self.pane = pane;
        self.asks_to_reset = false;
    }

    pub(super) fn prepare(&mut self) {
        let mut opener = std::process::Command::new(companion(OPENER));
        if let Err(error) = rikka_open::spawn_detached(&mut opener) {
            self.fail(error);
        }
    }

    fn work(
        &mut self,
        work: impl FnOnce(&Launcher) -> rikka_nt_launch::Result<()> + Send + 'static,
    ) {
        self.work_then(work, |_| {});
    }

    fn work_then(
        &mut self,
        work: impl FnOnce(&Launcher) -> rikka_nt_launch::Result<()> + Send + 'static,
        then: fn(&mut WindowsApps),
    ) {
        self.failure = None;
        self.writes.push_back(Write {
            work: Box::new(work),
            then,
        });
        self.write_next();
    }

    fn write_next(&mut self) {
        if self.is_writing {
            return;
        }
        let Ok(launcher) = self.launcher.clone() else {
            return self.writes.clear();
        };
        let Some(Write { work, then }) = self.writes.pop_front() else {
            return self.read();
        };
        self.is_writing = true;
        spawn_blocking(
            move || work(&launcher).map_err(|error| error.to_string()),
            move |page: &mut WindowsApps, done: Result<(), String>| {
                page.is_writing = false;
                then(page);
                if let Err(error) = done {
                    page.fail(error);
                }
                page.write_next();
            },
        );
    }

    fn change(&mut self, change: impl FnOnce(&mut Config) + Send + 'static) {
        self.work(move |launcher| {
            launcher.home().update(change)?;
            launcher.refresh().map(drop)
        });
    }

    pub(super) fn set(&mut self, change: impl FnOnce(&mut Settings) + Send + 'static) {
        self.work(move |launcher| {
            launcher
                .home()
                .update(|config| change(&mut config.settings))?;
            Ok(())
        });
    }

    pub(super) fn change_program(
        &mut self,
        program: String,
        change: impl FnOnce(&mut Program) + Send + 'static,
    ) {
        self.change(move |config| {
            if let Some(program) = config.program_mut(&program) {
                change(program);
            }
        });
    }

    pub(super) fn set_program(
        &mut self,
        program: String,
        change: impl FnOnce(&mut ProgramSettings) + Send + 'static,
    ) {
        self.work(move |launcher| {
            launcher.home().update(|config| {
                if let Some(program) = config.program_mut(&program) {
                    change(&mut program.settings);
                }
            })?;
            Ok(())
        });
    }

    pub(super) fn remove_program(&mut self, program: String) {
        self.work(move |launcher| {
            launcher.home().remove_program(&program)?;
            launcher.refresh().map(drop)
        });
    }

    pub(super) fn unfold(&mut self, program: String) {
        motion::reshape();
        self.unfolded = Some(program).filter(|program| !self.is_unfolded(program));
    }

    pub(super) fn launch(&mut self, invocation: &Invocation) {
        let Ok(launcher) = &self.launcher else {
            return;
        };
        if let Err(error) = launcher.start(invocation) {
            self.fail(error);
        }
    }

    pub(super) fn choose_program(&mut self) {
        let title = tr!("settings.windows-apps.apps.choose").to_string();
        let chooser = Chooser::open(title).parent(window_identifier());
        spawn_blocking(
            move || chooser.run().map_err(|error| error.to_string()),
            |page: &mut WindowsApps, picked: Result<ChooserResponse, String>| match picked {
                Ok(ChooserResponse::Files(files)) => {
                    if let Some(file) = files.into_iter().next() {
                        page.add_program(file);
                    }
                }
                Ok(ChooserResponse::Cancelled) => {}
                Err(error) => page.fail(error),
            },
        );
    }

    fn add_program(&mut self, file: std::path::PathBuf) {
        self.work(move |launcher| {
            let executable = launcher.home().read()?.drive().windows_path(&file);
            let name = program_name(&file);
            let mut added = String::new();
            let installation = launcher.home().update(|config| {
                added = config.add_program(&name, executable, String::new());
            })?;
            launcher.remember(&file)?;
            if let Err(error) = installation.save_icon(&added, &file, IconChoice::Index(0)) {
                tracing::debug!(%error, "failed to keep icon");
            }
            launcher.refresh().map(drop)
        });
    }

    pub(super) fn set_startup(&mut self, name: String, is_on: bool) {
        self.change(move |config| {
            config.startup.retain(|known| *known != name);
            if is_on {
                config.startup.push(name);
            }
        });
    }

    pub(super) fn stop(&mut self) {
        let Ok(launcher) = self.launcher.clone() else {
            return;
        };
        spawn_blocking(
            move || launcher.stop(),
            |page: &mut WindowsApps, ()| page.read(),
        );
    }

    pub(super) fn ask_to_reset(&mut self) {
        motion::reshape();
        self.asks_to_reset = !self.asks_to_reset;
    }

    pub(super) fn reset(&mut self) {
        motion::reshape();
        self.asks_to_reset = false;
        self.is_resetting = true;
        self.work_then(
            |launcher| launcher.reset().map(drop),
            |page| page.is_resetting = false,
        );
    }

    pub(super) fn open_drive(&mut self) {
        self.open(|reading| reading.installation.drive_folder());
    }

    pub(super) fn open_logs(&mut self) {
        self.open(|reading| reading.installation.logs());
    }

    fn open(&mut self, folder: fn(&Reading) -> std::path::PathBuf) {
        let Some(folder) = self.reading.as_ref().map(folder) else {
            return;
        };
        if let Err(error) = rikka_open::open(&folder.display().to_string()) {
            self.fail(error);
        }
    }

    pub(super) fn add_variable(&mut self) {
        let name = self.form.name.text().trim().to_owned();
        if name.is_empty() || name.contains(['=', '\0']) {
            return;
        }
        let value = self.form.value.text().to_owned();
        self.form = Form::default();
        self.set(move |settings| {
            let variables = &mut settings.variables;
            variables.retain(|known| !known.name.eq_ignore_ascii_case(&name));
            variables.push(rikka_nt_home::Variable { name, value });
        });
    }
}
