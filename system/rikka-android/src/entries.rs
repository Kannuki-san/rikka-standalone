use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rikka_android_server::System;
use rikka_android_session::App;
use rikka_xdg::DesktopFile;

use crate::Outcome;

const FOLDER: &str = "applications";
const PREFIX: &str = "rikka-android-app-";
const LINKS: &str = "rikka-android-links.desktop";
const NAME: &str = "Android";
const COMMAND: [&str; 2] = ["rikka", "android"];
const KEYWORD: &str = "android";

/// What the launcher of the desktop knows of apps.
#[derive(Debug)]
pub(crate) struct Entries {
    folder: PathBuf,
}

fn command<'a>(words: &[&'a str]) -> Vec<&'a str> {
    COMMAND.into_iter().chain(words.iter().copied()).collect()
}

fn write(path: &Path, file: &DesktopFile) -> io::Result<()> {
    let text = file.to_string();
    if fs::read_to_string(path).is_ok_and(|written| written == text) {
        return Ok(());
    }
    rikka_fs::replace(path, text)
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn describe(app: &App) -> DesktopFile {
    let file = DesktopFile::new(&app.label, &command(&["open", &app.package]))
        .keywords(&[KEYWORD])
        .startup_notify(false)
        .startup_wm_class(&app.package);
    let file = match &app.icon {
        Some(icon) => file.icon(icon.to_string_lossy()),
        None => file,
    };
    match app.types.is_empty() {
        true => file,
        false => file.opens(&app.types),
    }
}

impl Entries {
    pub(crate) fn of_person() -> Outcome<Self> {
        let data = rikka_dirs::data_home().ok_or("person has no folder for data")?;
        Ok(Self {
            folder: data.join(FOLDER),
        })
    }

    /// Lists the apps that are there now, and no others.
    pub(crate) fn follow(&self, system: &System) {
        if let Err(error) = self.write(&system.launched_apps(), &system.schemes()) {
            tracing::error!(%error, "launcher does not know the apps");
        }
    }

    fn write(&self, apps: &[App], schemes: &[String]) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let path = |app: &App| self.folder.join(format!("{PREFIX}{}.desktop", app.package));
        for app in apps {
            write(&path(app), &describe(app))?;
        }
        for entry in fs::read_dir(&self.folder)?.flatten() {
            let is_ours = entry.file_name().to_string_lossy().starts_with(PREFIX);
            let is_there = apps.iter().any(|app| path(app) == entry.path());
            if is_ours && !is_there {
                remove(&entry.path())?;
            }
        }
        let links = self.folder.join(LINKS);
        if schemes.is_empty() {
            return remove(&links);
        }
        let file = DesktopFile::new(NAME, &command(&["open-address"]))
            .unlisted()
            .startup_notify(false)
            .opens_addresses(schemes);
        write(&links, &file)
    }
}
