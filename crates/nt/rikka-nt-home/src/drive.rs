use std::fs;
use std::path::{Path, PathBuf};

use rikka_nt_files::person_name;

/// Drive C: of a person: a folder over the one of the installed Windows.
#[derive(Clone, Debug)]
pub struct Drive {
    top: PathBuf,
    base: Option<PathBuf>,
}

fn below<'a>(root: &Path, parts: impl Iterator<Item = &'a str>) -> (PathBuf, bool) {
    let mut path = root.to_owned();
    let mut is_there = true;
    for part in parts {
        let exact = path.join(part);
        if !is_there || exact.symlink_metadata().is_ok() {
            path = exact;
            continue;
        }
        let entries = fs::read_dir(&path).into_iter().flatten().flatten();
        let mut names = entries.map(|entry| entry.file_name());
        let found = names.find(|name| name.to_string_lossy().eq_ignore_ascii_case(part));
        is_there = found.is_some();
        path = found.map_or(exact, |name| path.join(name));
    }
    (path, is_there)
}

fn parts(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/']).filter(|part| !part.is_empty())
}

impl Drive {
    pub fn new(top: PathBuf, base: Option<PathBuf>) -> Self {
        Self { top, base }
    }

    /// The folder with what is different from the installed Windows, which is
    /// all the person and programs put there.
    pub fn folder(&self) -> &Path {
        &self.top
    }

    /// Where a file is that Windows names by a path, whose case does not
    /// matter. One that is nowhere is where it would be made.
    #[must_use]
    pub fn host_path(&self, path: &str) -> Option<PathBuf> {
        let path = self.expanded(path);
        let path = path.strip_prefix("\\??\\").unwrap_or(&path);
        if path.starts_with('/') {
            return Some(path.into());
        }
        let (drive, rest) = path.split_once(':')?;
        match drive.to_ascii_lowercase().as_str() {
            "z" => Some(below(Path::new("/"), parts(rest)).0),
            "c" => {
                let (own, is_there) = below(&self.top, parts(rest));
                let base = self.base.as_ref().filter(|_| !is_there);
                let installed = base.map(|base| below(base, parts(rest)));
                Some(match installed {
                    Some((path, true)) => path,
                    _ => own,
                })
            }
            _ => None,
        }
    }

    pub(crate) fn own_path(&self, path: &str) -> Option<PathBuf> {
        let path = self.expanded(path);
        let (drive, rest) = path.split_once(':')?;
        drive
            .eq_ignore_ascii_case("c")
            .then(|| below(&self.top, parts(rest)).0)
    }

    /// How Windows names a file.
    #[must_use]
    pub fn windows_path(&self, path: &Path) -> String {
        let roots = [Some(&self.top), self.base.as_ref()];
        let on_drive = roots
            .into_iter()
            .flatten()
            .find_map(|root| path.strip_prefix(root).ok());
        let shown = |path: &Path| path.to_string_lossy().replace('/', "\\");
        match on_drive {
            Some(path) => format!("C:\\{}", shown(path)),
            None => format!("Z:{}", shown(path)),
        }
    }

    /// The person's folder, as Windows names it.
    #[must_use]
    pub fn home(&self) -> String {
        format!("C:\\Users\\{}", person_name())
    }

    pub(crate) fn expanded(&self, path: &str) -> String {
        let home = self.home();
        let known = [
            ("%ProgramFiles%", "C:\\Program Files".to_owned()),
            ("%ProgramFiles(x86)%", "C:\\Program Files (x86)".to_owned()),
            ("%ProgramW6432%", "C:\\Program Files".to_owned()),
            (
                "%CommonProgramFiles%",
                "C:\\Program Files\\Common Files".to_owned(),
            ),
            ("%ProgramData%", "C:\\ProgramData".to_owned()),
            ("%ALLUSERSPROFILE%", "C:\\ProgramData".to_owned()),
            ("%PUBLIC%", "C:\\Users\\Public".to_owned()),
            ("%SystemRoot%", "C:\\Windows".to_owned()),
            ("%windir%", "C:\\Windows".to_owned()),
            ("%SystemDrive%", "C:".to_owned()),
            ("%APPDATA%", format!("{home}\\AppData\\Roaming")),
            ("%LOCALAPPDATA%", format!("{home}\\AppData\\Local")),
            ("%USERPROFILE%", home),
        ];
        let mut expanded = path.trim().trim_matches('"').to_owned();
        for (variable, value) in known {
            let variable = variable.to_ascii_lowercase();
            while let Some(at) = expanded.to_ascii_lowercase().find(&variable) {
                expanded.replace_range(at..at + variable.len(), &value);
            }
        }
        expanded
    }
}
