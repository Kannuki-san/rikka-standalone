use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rikka_mime::Database;
use rikka_nt_home::{Association, Discovered, Installation, Program, Registry};
use rikka_xdg::DesktopFile;

use crate::error::{At, Result};
use crate::invocation::{Invocation, LINK};

const PREFIX: &str = "rikka-windows-";
const LINKS: &str = "rikka-windows.links.desktop";
const STARTUP: &str = "rikka-windows.desktop";
const WINDOWS_NAME: &str = "Windows";
const COMMAND: [&str; 3] = ["rikka", "windows", "run"];
const CATEGORY: &str = "Utility";
const TOO_COMMON: [&str; 3] = [
    "application/octet-stream",
    "text/plain",
    "application/x-ms-dos-executable",
];

#[derive(Clone, Debug)]
pub(crate) struct Entries {
    pub(crate) applications: PathBuf,
    pub(crate) autostart: PathBuf,
}

fn command(invocation: &Invocation) -> Vec<String> {
    let mut words: Vec<String> = COMMAND.map(str::to_owned).to_vec();
    words.extend(invocation.to_arguments());
    words
}

fn write(path: &Path, text: &str) -> Result<()> {
    if fs::read_to_string(path).is_ok_and(|written| written == text) {
        return Ok(());
    }
    rikka_fs::replace(path, text).at(path)
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error).at(path),
        _ => Ok(()),
    }
}

fn mime_types(database: &Database, program: &Program, all: &[Association]) -> Vec<String> {
    let Some(executable) = program.target.executable() else {
        return Vec::new();
    };
    let own = all
        .iter()
        .filter(|known| known.executable.eq_ignore_ascii_case(executable));
    let types: BTreeSet<String> = own
        .flat_map(|known| database.for_name(Path::new(&format!("file.{}", known.extension))))
        .map(|mime| mime.as_str().to_owned())
        .filter(|mime| !TOO_COMMON.contains(&mime.as_str()))
        .collect();
    types.into_iter().collect()
}

impl Entries {
    fn path(&self, program: &str) -> PathBuf {
        self.applications.join(format!("{PREFIX}{program}.desktop"))
    }

    fn startup_path(&self) -> PathBuf {
        self.autostart.join(STARTUP)
    }

    fn present(&self) -> Vec<PathBuf> {
        let entries = fs::read_dir(&self.applications).into_iter().flatten();
        entries
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(PREFIX))
            .map(|entry| entry.path())
            .collect()
    }

    fn describe(
        installation: &Installation,
        program: &Program,
        mime_types: &[String],
    ) -> DesktopFile {
        let invocation = Invocation::Program {
            id: program.id.clone(),
            arguments: Vec::new(),
        };
        let mut file = DesktopFile::new(&program.name, &command(&invocation))
            .categories(&[CATEGORY])
            .keywords(&["windows"])
            .startup_notify(false);
        let icon = installation.icon(&program.id);
        if icon.is_file() {
            file = file.icon(icon.to_string_lossy());
        }
        if let Some(executable) = program.target.executable() {
            let name = executable.rsplit('\\').next().unwrap_or_default();
            file = file.startup_wm_class(name.to_lowercase());
        }
        if !mime_types.is_empty() {
            file = file.opens(mime_types);
        }
        file
    }

    fn follow_links(&self, schemes: &[String]) -> Result<()> {
        let path = self.applications.join(LINKS);
        if schemes.is_empty() {
            return remove(&path);
        }
        let words: Vec<&str> = COMMAND.into_iter().chain([LINK]).collect();
        let file = DesktopFile::new(WINDOWS_NAME, &words)
            .unlisted()
            .startup_notify(false)
            .opens_addresses(schemes);
        write(&path, &file.to_string())
    }

    pub(crate) fn follow(
        &self,
        installation: &Installation,
        registry: &Registry,
        discovered: &[Discovered],
    ) -> Result<()> {
        self.follow_links(&registry.schemes())?;
        let associations = registry.associations();
        let config = &installation.config;
        let shown = config.programs.iter().filter(|program| {
            program.is_in_launcher && !program.is_hidden && program.is_present(discovered)
        });
        let database = Database::load();
        let mut kept = Vec::new();
        for program in shown {
            let path = self.path(&program.id);
            let types = mime_types(&database, program, &associations);
            let file = Self::describe(installation, program, &types);
            write(&path, &file.to_string())?;
            kept.push(path);
        }
        for path in self.present() {
            if !kept.contains(&path) {
                remove(&path)?;
            }
        }
        let path = self.startup_path();
        if config.startup.is_empty() {
            return remove(&path);
        }
        let words = command(&Invocation::Startup);
        let file = DesktopFile::new(WINDOWS_NAME, &words).startup_notify(false);
        write(&path, &file.to_string())
    }
}
