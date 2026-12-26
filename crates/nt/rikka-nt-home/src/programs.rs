use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use rikka_image::{Image, Png};
use rikka_nt_files::person_name;
use rikka_nt_program::{Executable, IconChoice};
use rikka_nt_shortcut::ShellLink;

use crate::bases::Base;
use crate::config::{Config, Program, ProgramOrigin, ProgramSettings};
use crate::error::{At, Result};
use crate::installation::Installation;

const FOLDERS: [&str; 4] = [
    "%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs",
    "%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs",
    "%PUBLIC%\\Desktop",
    "%USERPROFILE%\\Desktop",
];
const STARTUP: &str = "Startup";
const DEEPEST: usize = 6;
const LARGEST_EXECUTABLE: u64 = 512 << 20;
const ICON_SIZE: u32 = 256;
const LINK: &str = "lnk";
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
    pub executable: String,
    pub arguments: String,
    pub working_folder: Option<String>,
    /// The file with its picture, and which of those in it.
    pub icon: (PathBuf, IconChoice),
}

fn is_companion(name: &str) -> bool {
    let name = name.to_lowercase();
    COMPANIONS.iter().any(|companion| name.contains(companion))
}

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
}

fn find_links(folder: &Path, depth: usize, links: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let is_startup = path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(STARTUP));
        if path.is_dir() {
            if depth < DEEPEST && !is_startup {
                find_links(&path, depth + 1, links);
            }
        } else if has_extension(&path, LINK) {
            links.push(path);
        }
    }
}

impl Installation {
    /// The programs shortcuts lead to that were not there from the start.
    #[must_use]
    pub fn discover(&self) -> Vec<Discovered> {
        let drive = self.drive();
        let mut links = Vec::new();
        for folder in FOLDERS {
            let folder = drive.host_path(folder);
            if let Some(folder) = folder.filter(|folder| folder.starts_with(drive.folder())) {
                find_links(&folder, 0, &mut links);
            }
        }
        links.retain(|link| !self.is_from_start(link));
        let mut found: Vec<Discovered> = Vec::new();
        for program in links.iter().filter_map(|link| self.read_link(link)) {
            let is_known = found.iter().any(|known| {
                known.executable.eq_ignore_ascii_case(&program.executable)
                    && known.arguments == program.arguments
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

    fn read_link(&self, path: &Path) -> Option<Discovered> {
        let drive = self.drive();
        let link = ShellLink::parse(&fs::read(path).ok()?).ok()?;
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
        let icon = link.icon.as_ref().and_then(|icon| {
            let path = drive.host_path(&icon.path)?;
            let choice = IconChoice::from_location(icon.index);
            path.is_file().then_some((path, choice))
        });
        Some(Discovered {
            name,
            executable: drive.windows_path(&executable),
            arguments: link.arguments.unwrap_or_default(),
            working_folder: link.working_dir,
            icon: icon.unwrap_or((executable, IconChoice::Index(0))),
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

impl Config {
    /// Lists programs that have shortcuts now, and forgets those whose
    /// shortcuts are gone. Gives the identifiers of the new and the forgotten.
    pub fn follow(&mut self, discovered: &[Discovered]) -> (Vec<String>, Vec<String>) {
        let mut forgotten = Vec::new();
        self.programs.retain(|program| {
            let is_kept = program.origin == ProgramOrigin::Added
                || discovered
                    .iter()
                    .any(|found| program.runs(&found.executable, &found.arguments));
            if !is_kept {
                forgotten.push(program.id.clone());
            }
            is_kept
        });
        let mut added = Vec::new();
        for found in discovered {
            let is_known = |known: &Program| known.runs(&found.executable, &found.arguments);
            if self.programs.iter().any(is_known) {
                continue;
            }
            added.push(self.insert(Program {
                id: String::new(),
                name: found.name.clone(),
                executable: found.executable.clone(),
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
        (added, forgotten)
    }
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
