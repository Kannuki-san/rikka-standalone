use std::io;
use std::path::{Path, PathBuf};

use rikka_android_session::Question;

/// Files an app wants the person to pick or to name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub title: String,
    /// The window it is for, by the name programs know it by.
    pub over: Option<String>,
    pub wish: Wish,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    /// Files that are there, of these types.
    Files {
        types: Vec<String>,
        is_several: bool,
    },
    Folder,
    /// A place for a file that is made now.
    NewFile {
        name: String,
    },
}

/// What the desktop does for apps that takes windows of its own.
pub trait Desk: std::fmt::Debug + Send + Sync + 'static {
    /// Asks the person and waits for the answer: the numbers of what they
    /// picked, or nothing if they turned away. The window lies over another one.
    fn ask(&self, question: &Question, over: Option<&str>) -> Vec<usize>;

    /// Opens an address no app has for its own.
    fn open(&self, address: &str) -> io::Result<()>;

    /// Opens the settings of the desktop where an action of Android's settings
    /// leads.
    fn open_settings(&self, action: &str) -> io::Result<()>;

    /// Opens a file of the person in a program of the desktop.
    fn open_file(&self, file: &Path) -> io::Result<()>;

    /// Has the person pick files, and waits for them. There are none if the
    /// person turned away.
    fn pick(&self, pick: &Pick) -> Vec<PathBuf>;
}
