use crate::registry::{Registry, Value};

const MACHINE: &str =
    "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const MACHINE_NARROW: &str =
    "\\REGISTRY\\MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const PERSON: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

/// Software somebody installed that can be removed again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Software {
    /// The key it is registered as.
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    /// How many bytes it said to take.
    pub size: Option<u64>,
    /// The command that removes it.
    pub uninstaller: String,
}

fn read(registry: &Registry, path: &str, id: &str) -> Option<Software> {
    let text = |name: &str| registry.text(path, name).filter(|text| !text.is_empty());
    let number = |name: &str| match registry.value(path, name) {
        Some(Value::Number(number)) => number,
        _ => 0,
    };
    if number("SystemComponent") != 0 || text("ParentKeyName").is_some() {
        return None;
    }
    let uninstaller = if number("WindowsInstaller") != 0 {
        format!("msiexec.exe /x {id}")
    } else {
        text("UninstallString")?
    };
    let size = u64::from(number("EstimatedSize")) * 1024;
    Some(Software {
        id: id.to_owned(),
        name: text("DisplayName")?,
        version: text("DisplayVersion"),
        publisher: text("Publisher"),
        size: (size > 0).then_some(size),
        uninstaller,
    })
}

impl Registry {
    /// The software somebody installed, by name.
    #[must_use]
    pub fn software(&self) -> Vec<Software> {
        let person = self.person().map(|person| format!("{person}\\{PERSON}"));
        let mut software: Vec<Software> = Vec::new();
        let roots = [MACHINE, MACHINE_NARROW].map(str::to_owned);
        for root in roots.into_iter().chain(person) {
            for id in self.subkeys(&root) {
                let path = format!("{root}\\{id}");
                if self.is_installed(&path) || software.iter().any(|known| known.id == id) {
                    continue;
                }
                software.extend(read(self, &path, &id));
            }
        }
        software.sort_by_cached_key(|software| software.name.to_lowercase());
        software
    }
}
