use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use rikka_android_home::{CancelToken, Error as HomeError, GoogleServices, Home, Release};
use serde::de::DeserializeOwned;

use crate::protocol::Answer;
use crate::service::{LIST, LISTENER_FILE, LISTENER_OPTION};
use crate::{App, Candidate, Error, Permission, Request, Result};

const PROGRAM: &str = "rikka-android";

/// How far the services of Google are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adding {
    /// The share that is there.
    Downloading(f32),
    Installing,
}

/// A way to the session of a person.
#[derive(Clone, Debug)]
pub struct Session {
    home: Home,
}

impl Session {
    #[must_use]
    pub fn new(home: Home) -> Self {
        Self { home }
    }

    /// Whether it runs.
    #[must_use]
    pub fn is_running(&self) -> bool {
        UnixStream::connect(self.home.socket()).is_ok()
    }

    /// The apps the session listed last, which does not start it.
    #[must_use]
    pub fn known_apps(&self) -> Vec<App> {
        let list = std::fs::read(self.home.folder().join(LIST));
        list.ok()
            .and_then(|list| serde_json::from_slice(&list).ok())
            .unwrap_or_default()
    }

    pub fn apps(&self) -> Result<Vec<App>> {
        self.ask(&Request::Apps)
    }

    /// What a package file would install, or why it cannot.
    pub fn inspect(&self, file: &Path) -> Result<Candidate> {
        let file = std::path::absolute(file)?;
        self.ask(&Request::Inspect { file })
    }

    /// Installs the app that package files make up, or updates it.
    pub fn install(&self, files: &[impl AsRef<Path>]) -> Result<App> {
        let files = files.iter().map(std::path::absolute);
        self.ask(&Request::Install {
            files: files.collect::<io::Result<_>>()?,
        })
    }

    /// Removes an app with all it has stored.
    pub fn uninstall(&self, package: &str) -> Result<()> {
        let package = package.to_owned();
        self.ask(&Request::Uninstall { package })
    }

    /// Adds Google's services, or updates those that are there, and tells of the
    /// share that is downloaded. All of them are there afterwards or none.
    pub fn add_google_services(
        &self,
        services: &GoogleServices,
        cancel: &CancelToken,
        on_progress: impl Fn(Adding) + Clone + Send + 'static,
    ) -> Result<()> {
        let downloads = self.home.downloads()?;
        let before = self.google_services()?;
        if before
            .iter()
            .any(|app| app.google != Some(services.edition))
        {
            return Err(Error::OtherEdition);
        }
        let told = on_progress.clone();
        let packages = services.download(downloads.folder(), cancel, move |fraction| {
            told(Adding::Downloading(fraction));
        })?;
        on_progress(Adding::Installing);
        let installed = packages
            .iter()
            .try_for_each(|files| match cancel.is_cancelled() {
                true => Err(HomeError::Cancelled.into()),
                false => self.install(files).map(drop),
            });
        if installed.is_err()
            && let Err(error) = self.remove_google_services_except(&before)
        {
            tracing::error!(%error, "failed to take back google services");
        }
        installed
    }

    /// The number Google knows this device by, once Google's services asked for
    /// one. Registering it lets the Play Store be used on a device Google has
    /// not certified.
    pub fn google_device(&self) -> Result<Option<String>> {
        self.ask(&Request::GoogleDevice)
    }

    fn google_services(&self) -> Result<Vec<App>> {
        let mut apps = self.apps()?;
        apps.retain(|app| app.google.is_some());
        Ok(apps)
    }

    /// Removes Google's services with all accounts they had.
    pub fn remove_google_services(&self) -> Result<()> {
        self.remove_google_services_except(&[])
    }

    fn remove_google_services_except(&self, kept: &[App]) -> Result<()> {
        let services = self.google_services()?;
        services
            .iter()
            .filter(|app| !kept.iter().any(|kept| kept.package == app.package))
            .try_for_each(|app| self.uninstall(&app.package))
    }

    pub fn open(&self, package: &str) -> Result<()> {
        let package = package.to_owned();
        self.ask(&Request::Open { package })
    }

    /// Opens files of the person in an app.
    pub fn open_files(&self, package: &str, files: &[PathBuf]) -> Result<()> {
        let files = files.iter().map(std::path::absolute);
        self.ask(&Request::OpenFiles {
            package: package.to_owned(),
            files: files.collect::<io::Result<_>>()?,
        })
    }

    /// Opens an address in the app that has it for its own.
    pub fn open_address(&self, address: &str) -> Result<()> {
        let address = address.to_owned();
        self.ask(&Request::OpenAddress { address })
    }

    /// What an app asks the person for.
    pub fn permissions(&self, package: &str) -> Result<Vec<Permission>> {
        let package = package.to_owned();
        self.ask(&Request::Permissions { package })
    }

    pub fn grant(&self, package: &str, permission: &str, is_granted: bool) -> Result<()> {
        self.ask(&Request::Grant {
            package: package.to_owned(),
            permission: permission.to_owned(),
            is_granted,
        })
    }

    /// Ends an app, or the whole session, if they run at all.
    pub fn stop(&self, package: Option<&str>) -> Result<()> {
        if !self.is_running() {
            return Ok(());
        }
        let package = package.map(str::to_owned);
        self.ask(&Request::Stop { package })
    }

    fn ask<T: DeserializeOwned>(&self, request: &Request) -> Result<T> {
        let mut stream = self.connect()?;
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        stream.write_all(&line)?;
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer)?;
        if answer.is_empty() {
            return Err(Error::Ended);
        }
        let answer: Answer = serde_json::from_str(&answer)?;
        Ok(serde_json::from_value(answer.map_err(Error::Refused)?)?)
    }

    fn connect(&self) -> Result<UnixStream> {
        let _alone = self.home.lock_session()?;
        let socket = self.home.socket();
        if let Ok(stream) = UnixStream::connect(&socket) {
            return Ok(stream);
        }
        if self.home.system(&Release::pinned()).is_none() {
            return Err(Error::NotInstalled);
        }
        match std::fs::remove_file(&socket) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        let listener = UnixListener::bind(&socket)?;
        let inherited = listener.as_raw_fd();
        let mut command = Command::new(rikka_open::companion(PROGRAM));
        command.arg(LISTENER_OPTION);
        unsafe {
            command.pre_exec(move || match libc::dup2(inherited, LISTENER_FILE) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        rikka_open::spawn_detached(&mut command)?;
        Ok(UnixStream::connect(&socket)?)
    }
}
