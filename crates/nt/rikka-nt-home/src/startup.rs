use std::fs;

use crate::installation::Installation;
use crate::registry::Registry;

const MACHINE: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
const MACHINE_NARROW: &str =
    "\\REGISTRY\\MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";
const PERSON: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const FOLDERS: [&str; 2] = [
    "%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs\\StartUp",
    "%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup",
];

/// Something Windows starts when the person logs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupItem {
    pub name: String,
    pub command: String,
}

impl Installation {
    /// What programs asked to be started at logon, by name.
    #[must_use]
    pub fn startup_items(&self, registry: &Registry) -> Vec<StartupItem> {
        let mut items = Vec::new();
        for root in [MACHINE, MACHINE_NARROW] {
            for (name, value) in registry.values(root) {
                let is_own = registry.changes_value(root, &name);
                if let Some(command) = value.text().filter(|_| is_own) {
                    let command = command.to_owned();
                    items.push(StartupItem { name, command });
                }
            }
        }
        let person = registry
            .person()
            .map(|person| format!("{person}\\{PERSON}"));
        for (name, value) in person.iter().flat_map(|path| registry.values(path)) {
            if let Some(command) = value.text() {
                let command = command.to_owned();
                items.push(StartupItem { name, command });
            }
        }
        let drive = self.drive();
        for folder in FOLDERS {
            let folder = drive.host_path(folder);
            let entries = folder.and_then(|folder| fs::read_dir(folder).ok());
            for entry in entries.into_iter().flatten().flatten() {
                let path = entry.path();
                let is_program = path.extension().is_some_and(|kind| {
                    ["lnk", "exe", "bat", "cmd"]
                        .iter()
                        .any(|known| kind.eq_ignore_ascii_case(known))
                });
                if let Some(name) = path.file_stem().filter(|_| is_program) {
                    items.push(StartupItem {
                        name: name.to_string_lossy().into_owned(),
                        command: format!("\"{}\"", drive.windows_path(&path)),
                    });
                }
            }
        }
        items.sort_by_cached_key(|item| item.name.to_lowercase());
        items.dedup_by(|item, before| item.name == before.name);
        items
    }
}
