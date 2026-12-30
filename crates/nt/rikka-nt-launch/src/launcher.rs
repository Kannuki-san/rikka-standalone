use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rikka_dirs::Paths;
use rikka_nt_home::{Bases, Home, IconChoice, Installation, ProgramSettings, ProgramTarget};

use crate::acquaintances::Acquaintances;
use crate::components::Component;
use crate::entries::Entries;
use crate::error::{Error, Result};
use crate::invocation::Invocation;
use crate::logs;
use crate::processes::{self, WindowsProcess};
use crate::runs::{Purpose, RunRecord, Runs};
use crate::shortcuts::ShortcutFolders;
use crate::supervise::{Plan, install, supervise};
use crate::target::{Programs, Target, scheme_of};

const WINDOWS: &str = "windows";
const COMMAND: &str = "rikka";
const RUNTIME: &str = "rikka-nt";

/// What is being done before programs can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preparation {
    /// Windows starts for the first time.
    Windows,
    /// What most programs count on is being installed.
    Runtimes { done: usize, total: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Absent {
    Forgotten,
    Unshown,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    /// What the program returned, unless it was killed.
    pub code: Option<i32>,
    pub elapsed: Duration,
}

/// Where a launcher finds and leaves everything.
#[derive(Clone, Debug)]
pub struct Folders {
    pub home: PathBuf,
    pub bases: Vec<PathBuf>,
    pub runs: PathBuf,
    /// Where the session has its socket.
    pub session: PathBuf,
    /// Where the desktop looks for programs, and for those it starts itself.
    pub applications: PathBuf,
    pub autostart: PathBuf,
    /// The program that runs those of Windows.
    pub runtime: PathBuf,
}

impl Folders {
    /// Those of the person.
    pub fn of_person() -> Result<Self> {
        let paths = Paths::resolve().map_err(|_| Error::NoHome)?;
        let home = Home::of_person(&paths);
        let transient = paths.runtime_dir().unwrap_or(paths.cache_dir());
        let data = rikka_dirs::data_home().ok_or(Error::NoHome)?;
        let config = rikka_dirs::config_home().ok_or(Error::NoHome)?;
        let bases = home.bases().iter().map(|bases| bases.folder().to_owned());
        Ok(Self {
            home: home.folder().to_owned(),
            bases: bases.collect(),
            runs: transient.join("windows").join("runs"),
            session: rikka_nt_home::session_folder(&paths),
            applications: data.join("applications"),
            autostart: config.join("autostart"),
            runtime: rikka_open::companion(RUNTIME),
        })
    }
}

/// Runs the programs of a person.
#[derive(Clone, Debug)]
pub struct Launcher {
    home: Home,
    runs: Runs,
    entries: Entries,
    session: PathBuf,
    runtime: PathBuf,
}

fn title_of(installation: &Installation, invocation: &Invocation) -> String {
    let of_file = |path: &Path| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    match invocation {
        Invocation::Program { id, .. } => {
            let program = installation.config.program(id);
            program.map_or_else(String::new, |program| program.name.clone())
        }
        Invocation::File { path, .. } => of_file(path),
        Invocation::Command(command) => {
            let (program, _) = rikka_nt_home::split_command(command);
            of_file(Path::new(&program.replace('\\', "/")))
        }
        Invocation::Link(address) => scheme_of(address),
        Invocation::Tool(tool) => tool.name().to_owned(),
        Invocation::Component(component) => component.name.to_owned(),
        Invocation::Startup | Invocation::Prepare => "Windows".to_owned(),
    }
}

fn own_settings<'a>(
    installation: &'a Installation,
    invocation: &Invocation,
) -> Option<&'a ProgramSettings> {
    match invocation {
        Invocation::Program { id, .. } => {
            let program = installation.config.program(id)?;
            Some(&program.settings)
        }
        Invocation::File { path, .. } => {
            let shown = installation.drive().windows_path(path);
            installation.config.settings_of(&shown)
        }
        _ => None,
    }
}

fn accepted(invocation: &Invocation, exit: Exit) -> Result<Exit> {
    match (invocation, exit.code) {
        (Invocation::Component(component), Some(code)) if code != 0 => Err(Error::Installer {
            name: component.name,
            code,
        }),
        _ => Ok(exit),
    }
}

impl Launcher {
    /// The one for the folders of the person.
    pub fn new() -> Result<Self> {
        Folders::of_person().map(Self::at)
    }

    #[must_use]
    pub fn at(folders: Folders) -> Self {
        Self {
            home: Home::new(folders.home, folders.bases.into_iter().map(Bases::new)),
            runs: Runs::new(folders.runs),
            entries: Entries {
                applications: folders.applications,
                autostart: folders.autostart,
            },
            session: folders.session,
            runtime: folders.runtime,
        }
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    pub fn runs(&self) -> &Runs {
        &self.runs
    }

    /// Whether a file of the desktop may run without asking the person: they
    /// said so before, or a program they installed put it on drive C:.
    #[must_use]
    pub fn knows(&self, file: &Path) -> bool {
        let is_on_drive = |file: PathBuf| file.starts_with(self.home.drive_folder());
        file.canonicalize().is_ok_and(is_on_drive) || self.acquaintances().knows(file)
    }

    /// Lets a file run from now on, for as long as it stays as it is.
    pub fn remember(&self, file: &Path) -> Result<()> {
        self.acquaintances().remember(file)
    }

    fn acquaintances(&self) -> Acquaintances {
        Acquaintances {
            file: self.home.folder().join("acquaintances.json"),
        }
    }

    /// Has another process run something and watch over it.
    pub fn start(&self, invocation: &Invocation) -> Result<()> {
        let mut command = Command::new(rikka_open::companion(COMMAND));
        command
            .args([WINDOWS, "run"])
            .args(invocation.to_arguments());
        rikka_open::spawn_detached(&mut command)
            .map(drop)
            .map_err(|error| Error::Spawn(std::io::Error::other(error)))
    }

    /// Makes drive C: ready for programs and gives it what most of them count
    /// on. What cannot be downloaded now is tried again the next time.
    pub fn prepare(&self, report: impl Fn(Preparation)) -> Result<()> {
        if !self.home.read()?.config.is_ready {
            report(Preparation::Windows);
            self.run(&Invocation::Prepare)?;
        }
        if !self.home.read()?.config.has_runtimes {
            self.add_runtimes(report)?;
        }
        Ok(())
    }

    fn add_runtimes(&self, report: impl Fn(Preparation)) -> Result<()> {
        let installation = self.home.read()?;
        let drive = installation.drive();
        let software = installation.registry()?.software();
        let missing: Vec<_> = Component::standard()
            .filter(|component| !component.is_installed(&drive, &software))
            .map(Invocation::Component)
            .collect();
        let total = missing.len();
        let (hand_over, arriving) = mpsc::channel();
        let has_all = thread::scope(|scope| {
            scope.spawn(|| {
                for component in &missing {
                    let fetched = Target::find(&installation, component);
                    let _ = hand_over.send(fetched);
                }
            });
            let mut has_all = true;
            for (done, component) in missing.iter().enumerate() {
                report(Preparation::Runtimes { done, total });
                let programs = arriving.recv().expect("each component is fetched");
                let added = self
                    .run_found(component, |_| programs)
                    .and_then(|exit| accepted(component, exit));
                if let Err(error) = added {
                    tracing::warn!(%error, "failed to add a runtime");
                    has_all &= !matches!(error, Error::Download { .. });
                }
            }
            has_all
        });
        self.refresh()?;
        if has_all {
            self.home.update(|config| config.has_runtimes = true)?;
        }
        Ok(())
    }

    /// Runs something and watches over it until it is done. The desktop shows
    /// the shortcuts it makes as they come, and all else it changed at the end.
    pub fn run(&self, invocation: &Invocation) -> Result<Exit> {
        let run = || {
            self.run_found(invocation, |installation| {
                Target::find(installation, invocation)
            })
        };
        let exit = if *invocation == Invocation::Prepare {
            run()?
        } else {
            let take_in = || {
                if let Err(error) = self.take_in(Absent::Unshown) {
                    tracing::warn!(%error, "failed to take in shortcuts");
                }
            };
            ShortcutFolders::of(&self.home.read()?).during(take_in, run)?
        };
        self.refresh()?;
        accepted(invocation, exit)
    }

    fn run_found(
        &self,
        invocation: &Invocation,
        find: impl FnOnce(&Installation) -> Result<Programs>,
    ) -> Result<Exit> {
        let installation = self.home.begin()?;
        let purpose = match invocation {
            Invocation::Program { id, .. } => Purpose::Program(id.clone()),
            Invocation::Component(component) => Purpose::Component(component.id.to_owned()),
            Invocation::Startup => Purpose::Startup,
            Invocation::Prepare => Purpose::Prepare,
            _ => Purpose::Other,
        };
        let started = jiff::Timestamp::now();
        let shown = started.to_zoned_datetime(jiff::tz::TimeZone::system());
        let log = installation
            .logs()
            .join(format!("{}.log", shown.strftime("%Y%m%d-%H%M%S%.3f")));
        let in_use = self.runs.list().into_iter().map(|run| run.log);
        logs::prune(&installation.logs(), &in_use.collect());
        let registration = self.runs.register(&RunRecord {
            purpose: purpose.clone(),
            title: title_of(&installation, invocation),
            supervisor: std::process::id(),
            started: started.as_second(),
            log: log.clone(),
        })?;
        let own = own_settings(&installation, invocation);
        let settings = &installation.config.settings;
        let settings = own.map_or_else(|| settings.clone(), |own| settings.with(own));
        let programs = find(&installation)?;
        let plan = Plan {
            runtime: &self.runtime,
            targets: &programs.targets,
            log: &log,
            is_fast: settings.performance_mode && matches!(purpose, Purpose::Program(_)),
            is_detailed: settings.detailed_log,
            has_secret_arguments: matches!(invocation, Invocation::Link(_)),
        };
        let supervised = match invocation {
            Invocation::Component(component) => install(&plan, component.restart_code),
            _ => supervise(&plan),
        };
        drop(registration);
        let (code, elapsed) = supervised?;
        if purpose == Purpose::Prepare && code != Some(0) {
            return Err(Error::Preparation);
        }
        self.home.update(|config| {
            config.is_ready = true;
            if let Purpose::Program(program) = &purpose
                && let Some(played) = config.program_mut(program)
            {
                if matches!(played.target, ProgramTarget::Executable(_)) {
                    played.play_seconds += elapsed.as_secs();
                }
                played.last_played = Some(jiff::Timestamp::now().as_second());
            }
        })?;
        Ok(Exit { code, elapsed })
    }

    /// Lists the programs that have shortcuts now, and has the desktop show
    /// them.
    pub fn refresh(&self) -> Result<Installation> {
        self.take_in(Absent::Forgotten)
    }

    fn take_in(&self, absent: Absent) -> Result<Installation> {
        let _alone = self.home.lock_refresh()?;
        let installation = self.home.read()?;
        let registry = installation.registry()?;
        let discovered = installation.discover(&registry);
        let mut forgotten = Vec::new();
        let installation = self.home.update(|config| {
            if absent == Absent::Forgotten {
                forgotten = config.forget_absent(&discovered);
            }
            config.list(&discovered);
        })?;
        for program in &forgotten {
            let _ = fs::remove_file(installation.icon(program));
        }
        for program in &installation.config.programs {
            if installation.icon(&program.id).is_file() {
                continue;
            }
            let found = discovered
                .iter()
                .find(|found| program.runs(&found.target, &found.arguments));
            let own = || {
                let path = installation
                    .drive()
                    .host_path(program.target.executable()?)?;
                Some((path, IconChoice::Index(0)))
            };
            let icon = found.and_then(|found| found.icon.clone()).or_else(own);
            if let Some((file, choice)) = icon
                && let Err(error) = installation.save_icon(&program.id, &file, choice)
            {
                tracing::debug!(program = program.name, %error, "failed to keep icon");
            }
        }
        self.entries.follow(&installation, &registry, &discovered)?;
        Ok(installation)
    }

    /// The processes of Windows that run.
    #[must_use]
    pub fn processes(&self) -> Vec<WindowsProcess> {
        processes::processes(&self.session)
    }

    /// Ends one process of Windows.
    pub fn end(&self, process: u32) {
        processes::end_one(&self.session, process);
    }

    /// Ends all that runs, programs before the system, and waits until it is
    /// gone.
    pub fn stop(&self) {
        processes::stop(&self.session);
    }

    /// Ends all that runs and makes drive C: as it was when it was new.
    pub fn reset(&self) -> Result<Installation> {
        self.stop();
        self.home.reset()?;
        self.prepare(|_| {})?;
        self.refresh()
    }
}
