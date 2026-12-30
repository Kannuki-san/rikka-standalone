use std::path::PathBuf;

use rikka_android_home::Edition;
use serde::{Deserialize, Serialize};

/// An app the person has installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// The name of its package.
    pub package: String,
    /// What the person knows it by.
    pub label: String,
    pub version: Option<String>,
    pub icon: Option<PathBuf>,
    pub is_running: bool,
    /// The types of the files it opens, by their MIME names.
    pub types: Vec<String>,
    /// Whether it is written for ARM processors and translated.
    pub is_translated: bool,
    /// Whose services of Google it is a part of.
    #[serde(default)]
    pub google: Option<Edition>,
}

/// What a package file would install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub package: String,
    pub label: String,
    pub version: Option<String>,
    /// The version it would replace, if the app is there already.
    pub installed: Option<String>,
    /// What the app may ask the person for, in the person's language.
    pub permissions: Vec<String>,
}

/// Something an app may only do if the person lets it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permission {
    pub name: String,
    /// What it is, in the person's language.
    pub label: String,
    pub is_granted: bool,
}

/// What somebody wants of the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Apps,
    Inspect {
        file: PathBuf,
    },
    /// Installs the app that all these files make up.
    Install {
        files: Vec<PathBuf>,
    },
    Uninstall {
        package: String,
    },
    Open {
        package: String,
    },
    OpenFiles {
        package: String,
        files: Vec<PathBuf>,
    },
    OpenAddress {
        address: String,
    },
    Permissions {
        package: String,
    },
    Grant {
        package: String,
        permission: String,
        is_granted: bool,
    },
    /// The number Google knows this device by.
    GoogleDevice,
    /// Ends an app, or all of them with the session.
    Stop {
        package: Option<String>,
    },
}

/// Something the person is asked in a window of the desktop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Question {
    /// Whether an app may do things, by what they are called.
    Permissions {
        app: String,
        icon: Option<PathBuf>,
        permissions: Vec<String>,
    },
    /// Whether an app may install another one, or a newer version of it.
    Install {
        app: String,
        version: Option<String>,
        by: String,
        is_update: bool,
    },
    /// Whether an app may be removed with all it has stored.
    Uninstall { app: String, icon: Option<PathBuf> },
    /// Whether an app may act as the person at a service.
    Account {
        app: String,
        icon: Option<PathBuf>,
        account: String,
    },
    /// Who or what is to be used.
    Choice {
        purpose: Purpose,
        choices: Vec<Choice>,
    },
}

/// What the person picks something for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    Open,
    Share,
    Account,
}

/// Somebody or something the person can pick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    App {
        label: String,
        icon: Option<PathBuf>,
    },
    /// The program the desktop has for such files.
    Desktop,
    /// The clipboard of the desktop.
    Copy,
    /// A file of the person.
    Save,
    /// Somebody the person is for some service.
    Account { name: String, icon: Option<PathBuf> },
    /// Somebody new, for a service of this name.
    NewAccount {
        label: String,
        icon: Option<PathBuf>,
    },
}

pub(crate) type Answer = std::result::Result<serde_json::Value, String>;
