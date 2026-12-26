use std::fs::File;
use std::path::PathBuf;

use rustix::fs::{FlockOperation, flock};

use crate::bases::Base;
use crate::config::Config;
use crate::drive::Drive;
use crate::error::Result;
use crate::home::DRIVE;
use crate::registry::Registry;

/// The Windows of a person as it is at a moment: the installed one with their
/// changes over it.
#[derive(Clone, Debug)]
pub struct Installation {
    pub folder: PathBuf,
    pub config: Config,
    /// The installed Windows drive C: starts as, if there is one.
    pub base: Option<Base>,
}

impl Installation {
    /// The folder with what is different on drive C:.
    #[must_use]
    pub fn drive_folder(&self) -> PathBuf {
        self.folder.join(DRIVE)
    }

    /// Keeps what programs deleted of the installed Windows.
    #[must_use]
    pub fn removed(&self) -> PathBuf {
        self.folder.join("removed")
    }

    #[must_use]
    pub fn drive(&self) -> Drive {
        let base = self.base.as_ref().map(Base::drive);
        Drive::new(self.drive_folder(), base)
    }

    #[must_use]
    pub fn logs(&self) -> PathBuf {
        self.folder.join("logs")
    }

    #[must_use]
    pub fn icons(&self) -> PathBuf {
        self.folder.join("icons")
    }

    #[must_use]
    pub fn icon(&self, program: &str) -> PathBuf {
        self.icons().join(format!("{program}.png"))
    }

    /// What its registry says now.
    pub fn registry(&self) -> Result<Registry> {
        Registry::open(self)
    }

    /// Whether a session has it open.
    #[must_use]
    pub fn is_running(&self) -> bool {
        const PRESENCE: &str = "registry.users";
        let presence = File::open(self.drive_folder().join(PRESENCE));
        presence.is_ok_and(|file| flock(&file, FlockOperation::NonBlockingLockExclusive).is_err())
    }
}
