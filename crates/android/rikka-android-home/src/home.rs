use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use rikka_dirs::Paths;
use rikka_file_format::JsonFormat;
use rikka_xdg::DesktopFile;
use rustix::fs::{FlockOperation, flock};

use crate::error::{At, Result};
use crate::{Config, Release};

const FORMAT: JsonFormat = JsonFormat::new("rikka-android");
const NAME: &str = "Android";
const SESSION: &str = "rikka-android";
const WITH_DESKTOP: &str = "--with-desktop";
const AUTOSTART: &str = "autostart/rikka-android.desktop";
const FOLDER: &str = "android";
const CONFIG: &str = "android.json";
const LOCK: &str = "android.lock";
const SESSION_LOCK: &str = "session.lock";
const DATA: &str = "data";
const DOWNLOADS: &str = "downloads";
const RELEASES: &str = "releases";
const SOCKET: &str = "session.sock";
const ROOT: &str = "root";
const SYSTEM_VARIABLE: &str = "RIKKA_ANDROID_SYSTEM";

pub(crate) fn lock(folder: &Path, name: &str) -> Result<File> {
    fs::create_dir_all(folder).at(folder)?;
    let path = folder.join(name);
    let file = File::create(&path).at(&path)?;
    flock(&file, FlockOperation::LockExclusive)
        .map_err(io::Error::from)
        .at(&path)?;
    Ok(file)
}

/// The folders a person's Android lives in.
#[derive(Clone, Debug)]
pub struct Home {
    folder: PathBuf,
    transient: PathBuf,
    system: Option<PathBuf>,
    autostart: Option<PathBuf>,
}

impl Home {
    /// The one in a folder, with another for what only matters while it runs.
    pub fn new(folder: impl Into<PathBuf>, transient: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            transient: transient.into(),
            system: None,
            autostart: None,
        }
    }

    /// That of the person who runs this.
    #[must_use]
    pub fn of_person(paths: &Paths) -> Self {
        let transient = paths.runtime_dir().unwrap_or(paths.cache_dir());
        Self {
            autostart: rikka_dirs::config_home().map(|config| config.join(AUTOSTART)),
            system: std::env::var_os(SYSTEM_VARIABLE).map(PathBuf::from),
            ..Self::new(paths.data_dir().join(FOLDER), transient.join(FOLDER))
        }
    }

    /// Changes whenever something in [`Config`] does.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// What apps know as `/data`.
    #[must_use]
    pub fn data(&self) -> PathBuf {
        self.folder.join(DATA)
    }

    /// Where the running session answers.
    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.transient.join(SOCKET)
    }

    /// Where the file system of apps is put together.
    #[must_use]
    pub fn root(&self) -> PathBuf {
        self.transient.join(ROOT)
    }

    /// Where files lie that are only needed until they are installed.
    #[must_use]
    pub fn downloads(&self) -> PathBuf {
        self.folder.join(DOWNLOADS)
    }

    pub(crate) fn releases(&self) -> PathBuf {
        self.folder.join(RELEASES)
    }

    /// The folder with the partitions of Android, once a release is there.
    #[must_use]
    pub fn system(&self, release: &Release) -> Option<PathBuf> {
        let folder = self.system.clone();
        let folder = folder.unwrap_or_else(|| self.releases().join(&release.name));
        folder.is_dir().then_some(folder)
    }

    pub fn config(&self) -> Result<Config> {
        match FORMAT.load(self.folder.join(CONFIG)) {
            Err(rikka_file_format::Error::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Ok(Config::default())
            }
            config => Ok(config?),
        }
    }

    /// Changes what was chosen, alone among all processes.
    pub fn update(&self, change: impl FnOnce(&mut Config)) -> Result<Config> {
        let _alone = lock(&self.folder, LOCK)?;
        let before = self.config()?;
        let mut config = before.clone();
        change(&mut config);
        if config != before {
            FORMAT.save(self.folder.join(CONFIG), &config)?;
            self.follow_start(&config)?;
        }
        Ok(config)
    }

    fn follow_start(&self, config: &Config) -> Result<()> {
        let Some(entry) = &self.autostart else {
            return Ok(());
        };
        if !config.starts_with_desktop {
            return match fs::remove_file(entry) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error).at(entry),
                _ => Ok(()),
            };
        }
        let file = DesktopFile::new(NAME, &[SESSION, WITH_DESKTOP]).startup_notify(false);
        rikka_fs::replace(entry, file.to_string()).at(entry)
    }

    /// The option the program of the session is started with at the start of the
    /// desktop.
    pub const WITH_DESKTOP: &'static str = WITH_DESKTOP;

    /// Alone among all processes for as long as the file is kept, so that only
    /// one of them starts or ends a session.
    pub fn lock_session(&self) -> Result<File> {
        lock(&self.transient, SESSION_LOCK)
    }
}
