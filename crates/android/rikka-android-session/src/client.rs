use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use rikka_android_home::{CancelToken, GoogleServices, Home, Release};
use serde::de::DeserializeOwned;

use crate::protocol::Answer;
use crate::service::{LIST, LISTENER_FILE, LISTENER_OPTION};
use crate::{App, Candidate, Error, Permission, Request, Result};

const PROGRAM: &str = "rikka-android";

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

    /// Installs a package file, or updates the app in it.
    pub fn install(&self, file: &Path) -> Result<App> {
        let file = std::path::absolute(file)?;
        self.ask(&Request::Install { file })
    }

    /// Removes an app with all it has stored.
    pub fn uninstall(&self, package: &str) -> Result<()> {
        let package = package.to_owned();
        self.ask(&Request::Uninstall { package })
    }

    /// Adds a release of the stand-in for Google's services, or replaces the one
    /// that is there, and tells of the share that is downloaded.
    pub fn add_google_services(
        &self,
        services: &GoogleServices,
        cancel: &CancelToken,
        on_progress: impl Fn(f32) + Clone + Send + 'static,
    ) -> Result<()> {
        let folder = self.home.downloads();
        let done = services
            .download(&folder, cancel, on_progress)
            .map_err(Error::Home)
            .and_then(|files| {
                files
                    .iter()
                    .try_for_each(|file| self.install(file).map(drop))
            });
        std::fs::remove_dir_all(&folder)?;
        done
    }

    /// Removes the stand-in for Google's services with all accounts it had.
    pub fn remove_google_services(&self) -> Result<()> {
        let known = self.apps()?;
        for package in GoogleServices::PACKAGES {
            if known.iter().any(|app| app.package == package) {
                self.uninstall(package)?;
            }
        }
        Ok(())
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
