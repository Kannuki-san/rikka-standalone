use std::path::PathBuf;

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
    /// Whether it is written for ARM processors and translated.
    pub is_translated: bool,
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
    Install {
        file: PathBuf,
    },
    Uninstall {
        package: String,
    },
    Open {
        package: String,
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
        version: String,
        by: String,
        is_update: bool,
    },
    /// Whether an app may be removed with all it has stored.
    Uninstall { app: String, icon: Option<PathBuf> },
    /// Which app is meant.
    Choice { apps: Vec<Choice> },
}

/// An app the person can pick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub icon: Option<PathBuf>,
}

/// What came of a request, or why nothing did.
pub(crate) type Answer = std::result::Result<serde_json::Value, String>;
