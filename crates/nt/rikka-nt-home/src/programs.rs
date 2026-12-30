use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use rikka_image::{Image, Png};
use rikka_nt_files::person_name;
use rikka_nt_program::{Executable, IconChoice};
use rikka_nt_shortcut::{IconLocation, InternetShortcut, ShellLink};

use crate::bases::Base;
use crate::config::{Config, Program, ProgramOrigin, ProgramSettings, ProgramTarget};
use crate::error::{At, Result};
use crate::installation::Installation;
use crate::registry::Registry;

const MENUS: [&str; 2] = [
    "%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs",
    "%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs",
];
const DESKTOPS: [&str; 2] = ["%PUBLIC%\\Desktop", "%USERPROFILE%\\Desktop"];
const STARTUP: &str = "Startup";
const DEEPEST: usize = 6;
const LARGEST_EXECUTABLE: u64 = 512 << 20;
const LARGEST_SHORTCUT: u64 = 1 << 20;
const ICON_SIZE: u32 = 256;
const LINK: &str = "lnk";
const INTERNET_SHORTCUT: &str = "url";
const COMPANIONS: [&str; 6] = [
    "unins",
    "uninstall",
    "deinstall",
    "remove",
    "readme",
    "helper",
];

/// A program a shortcut leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovered {
    pub name: String,
    pub target: ProgramTarget,
    pub arguments: String,
    pub working_folder: Option<String>,
    /// The file with its picture, and which of those in it.
    pub icon: Option<(PathBuf, IconChoice)>,
}

/// Whether a file is named as shortcuts are.
#[must_use]
pub fn is_shortcut(path: &Path) -> bool {
    has_extension(path, LINK) || has_extension(path, INTERNET_SHORTCUT)
}

fn is_companion(name: &str) -> bool {
    let name = name.to_lowercase();
    COMPANIONS.iter().any(|companion| name.contains(companion))
}

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
}

fn find_shortcuts(folder: &Path, depth: usize, shortcuts: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let is_startup = path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(STARTUP));
        if path.is_dir() {
            if depth < DEEPEST && !is_startup {
                find_shortcuts(&path, depth + 1, shortcuts);
            }
        } else if is_shortcut(&path) {
            shortcuts.push(path);
        }
    }
}

impl Installation {
    /// The folders of the start menu, which need not exist yet. Shortcuts are
    /// at any depth.
    #[must_use]
    pub fn menus(&self) -> Vec<PathBuf> {
        self.own_folders(MENUS)
    }

    /// The folders shown on the desktop, which need not exist yet.
    #[must_use]
    pub fn desktops(&self) -> Vec<PathBuf> {
        self.own_folders(DESKTOPS)
    }

    fn own_folders(&self, folders: [&str; 2]) -> Vec<PathBuf> {
        let drive = self.drive();
        folders
            .iter()
            .filter_map(|folder| drive.own_path(folder))
            .collect()
    }

    /// The programs shortcuts lead to that were not there from the start.
    #[must_use]
    pub fn discover(&self, registry: &Registry) -> Vec<Discovered> {
        let mut shortcuts = Vec::new();
        for folder in self.menus().iter().chain(&self.desktops()) {
            find_shortcuts(folder, 0, &mut shortcuts);
        }
        shortcuts.retain(|shortcut| !self.is_from_start(shortcut));
        let mut found: Vec<Discovered> = Vec::new();
        let programs = shortcuts.iter().filter_map(|shortcut| {
            if has_extension(shortcut, LINK) {
                self.read_link(shortcut)
            } else {
                self.read_internet_shortcut(shortcut, registry)
            }
        });
        for program in programs {
            let is_known = found.iter().any(|known| {
                known.target.is_same(&program.target) && known.arguments == program.arguments
            });
            if !is_known {
                found.push(program);
            }
        }
        found
    }

    fn is_from_start(&self, path: &Path) -> bool {
        let home = self.drive_folder().join("Users").join(person_name());
        let base = self.base.as_ref().map(Base::drive);
        path.strip_prefix(home)
            .ok()
            .zip(base)
            .is_some_and(|(own, base)| base.join("Users/Default").join(own).exists())
    }

    fn icon_at(&self, location: &IconLocation) -> Option<(PathBuf, IconChoice)> {
        let path = self.drive().host_path(&location.path)?;
        let choice = IconChoice::from_location(location.index);
        path.is_file().then_some((path, choice))
    }

    fn read_internet_shortcut(&self, path: &Path, registry: &Registry) -> Option<Discovered> {
        let shortcut = InternetShortcut::parse(&read_shortcut(path)?).ok()?;
        let opener = registry.program_behind(&shortcut.address)?;
        if !self.drive().host_path(&opener)?.is_file() {
            return None;
        }
        Some(Discovered {
            name: path.file_stem()?.to_string_lossy().into_owned(),
            target: ProgramTarget::Address(shortcut.address),
            arguments: String::new(),
            working_folder: shortcut.working_dir,
            icon: shortcut.icon.and_then(|icon| self.icon_at(&icon)),
        })
    }

    fn read_link(&self, path: &Path) -> Option<Discovered> {
        let drive = self.drive();
        let link = ShellLink::parse(&read_shortcut(path)?).ok()?;
        let name = path.file_stem()?.to_string_lossy().into_owned();
        let target = link.target.clone().or_else(|| {
            let relative = link.relative_path.as_deref()?.replace('\\', "/");
            Some(drive.windows_path(&path.parent()?.join(relative)))
        })?;
        let executable = drive.host_path(&target)?;
        let is_program = has_extension(&executable, "exe") && executable.is_file();
        let file = executable.file_name()?.to_string_lossy();
        if !is_program || is_companion(&name) || is_companion(&file) {
            return None;
        }
        let icon = link.icon.as_ref().and_then(|icon| self.icon_at(icon));
        Some(Discovered {
            name,
            target: ProgramTarget::Executable(drive.windows_path(&executable)),
            arguments: link.arguments.unwrap_or_default(),
            working_folder: link.working_dir,
            icon: icon.or(Some((executable, IconChoice::Index(0)))),
        })
    }

    /// Keeps the picture of a program, if it has one.
    pub fn save_icon(&self, program: &str, file: &Path, choice: IconChoice) -> Result<()> {
        let bytes = if has_extension(file, "ico") {
            fs::read(file).ok()
        } else {
            read_executable(file).ok().and_then(|bytes| {
                let executable = Executable::parse(&bytes).ok()?;
                executable.icon(choice).ok().flatten()
            })
        };
        let Some(bytes) = bytes else {
            return Ok(());
        };
        let icon = Image::from_bytes(&bytes)?.thumbnail(ICON_SIZE, ICON_SIZE)?;
        let folder = self.icons();
        fs::create_dir_all(&folder).at(&folder)?;
        Ok(icon.write(Png).to(self.icon(program))?)
    }
}

impl Program {
    /// Whether the person added it or it still has a shortcut.
    #[must_use]
    pub fn is_present(&self, discovered: &[Discovered]) -> bool {
        self.origin == ProgramOrigin::Added
            || discovered
                .iter()
                .any(|found| self.runs(&found.target, &found.arguments))
    }
}

impl Config {
    /// Forgets programs whose shortcuts are gone, with all the person chose
    /// for them. Gives their identifiers.
    pub fn forget_absent(&mut self, discovered: &[Discovered]) -> Vec<String> {
        let is_absent = |program: &mut Program| !program.is_present(discovered);
        self.programs
            .extract_if(.., is_absent)
            .map(|program| program.id)
            .collect()
    }

    /// Lists programs that have shortcuts now. Gives the identifiers of the
    /// new ones.
    pub fn list(&mut self, discovered: &[Discovered]) -> Vec<String> {
        let mut added = Vec::new();
        for found in discovered {
            let is_known = |known: &Program| known.runs(&found.target, &found.arguments);
            if self.programs.iter().any(is_known) {
                continue;
            }
            added.push(self.insert(Program {
                id: String::new(),
                name: found.name.clone(),
                target: found.target.clone(),
                arguments: found.arguments.clone(),
                working_folder: found.working_folder.clone(),
                origin: ProgramOrigin::StartMenu,
                is_hidden: false,
                is_in_launcher: true,
                play_seconds: 0,
                last_played: None,
                settings: ProgramSettings::default(),
            }));
        }
        added
    }
}

fn read_shortcut(path: &Path) -> Option<Vec<u8>> {
    rikka_fs::read_at_most(path, LARGEST_SHORTCUT).ok()
}

fn read_executable(path: &Path) -> io::Result<Vec<u8>> {
    const HEADERS_LEN: u64 = 64 << 10;
    if !path.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    (&mut file).take(HEADERS_LEN).read_to_end(&mut bytes)?;
    let len = Executable::parse(&bytes)
        .map_err(io::Error::other)?
        .file_len();
    if len > LARGEST_EXECUTABLE {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    file.take(len.saturating_sub(bytes.len() as u64))
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The company a program says it is from, which nobody has checked.
#[must_use]
pub fn program_maker(executable: &Path) -> Option<String> {
    let bytes = read_executable(executable).ok()?;
    let strings = Executable::parse(&bytes).ok()?.version_strings().ok()??;
    let maker = strings.company_name?;
    Some(maker.trim().to_owned()).filter(|maker| !maker.is_empty())
}

/// What a program calls itself, or else its file.
#[must_use]
pub fn program_name(executable: &Path) -> String {
    let named = || {
        let bytes = read_executable(executable).ok()?;
        let strings = Executable::parse(&bytes).ok()?.version_strings().ok()??;
        let name = strings.product_name.or(strings.file_description)?;
        Some(name).filter(|name| !name.trim().is_empty())
    };
    named().unwrap_or_else(|| {
        let stem = executable.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    })
}
