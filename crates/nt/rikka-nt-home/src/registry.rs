use rikka_encoding::from_utf16_bytes_lossy;
use rikka_nt_files::MappedFile;
use std::collections::BTreeMap;
use std::fs;
use std::io;

use rikka_nt_hive::changes;
use rikka_nt_hive::journal::{self, Change};
use rikka_nt_hive::{Hive, folded};

use crate::error::{At, Result};
use crate::installation::Installation;

const TEXT: u32 = 1;
const EXPANDABLE_TEXT: u32 = 2;
const NUMBER: u32 = 4;
const SOFTWARE: &str = "\\REGISTRY\\MACHINE\\SOFTWARE";
const ACCOUNT_FILE: &str = "person.sid";

/// What a value of the registry holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(u32),
    Other,
}

impl Value {
    fn new(kind: u32, data: &[u8]) -> Self {
        match kind {
            TEXT | EXPANDABLE_TEXT => {
                let text = from_utf16_bytes_lossy(data);
                Self::Text(text.trim_end_matches('\0').to_owned())
            }
            NUMBER => data.first_chunk().map_or(Self::Other, |number| {
                Self::Number(u32::from_le_bytes(*number))
            }),
            _ => Self::Other,
        }
    }

    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct Changed {
    name: String,
    is_deleted: bool,
    is_anew: bool,
    values: BTreeMap<String, Option<(String, Value)>>,
}

/// The registry of a person as its files have it, for looking at while
/// no program needs to run. It knows the settings of programs, for the machine
/// and for the person.
#[derive(Debug)]
pub struct Registry {
    software: Option<Hive<MappedFile>>,
    changed: BTreeMap<String, Changed>,
    person: Option<String>,
}

fn parent_and_name(path: &str) -> Option<(&str, &str)> {
    path.rsplit_once('\\')
        .filter(|(parent, _)| !parent.is_empty())
}

impl Registry {
    pub(crate) fn open(installation: &Installation) -> Result<Self> {
        let folder = installation.drive_folder();
        let read = |name: &str| {
            let path = folder.join(name);
            match fs::read(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                read => read.at(&path).map(Some),
            }
        };
        let journal = read(journal::NAME)?.unwrap_or_default();
        let mut all = match read(changes::NAME)? {
            Some(bytes) => changes::all(&Hive::new(bytes)?.root()?)?,
            None => Vec::new(),
        };
        all.extend(journal::decode_all(journal::records(&journal)));
        let software = match &installation.base {
            Some(base) => {
                let path = base.drive().join("Windows/System32/config/SOFTWARE");
                let file = fs::File::open(&path).at(&path)?;
                Some(Hive::new(MappedFile::new(&file).at(&path)?)?)
            }
            None => None,
        };
        let person = fs::read_to_string(folder.join(ACCOUNT_FILE)).ok();
        let mut registry = Self {
            software,
            changed: BTreeMap::new(),
            person: person.map(|person| person.trim().to_owned()),
        };
        for change in all {
            registry.apply(change);
        }
        Ok(registry)
    }

    /// The part of the registry that is the person's own.
    #[must_use]
    pub fn person(&self) -> Option<String> {
        let person = self.person.as_ref()?;
        Some(format!("\\REGISTRY\\USER\\{person}"))
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::CreateKey { path, .. } => {
                self.ensure(&path);
            }
            Change::SetValue {
                path,
                name,
                kind,
                data,
            } => {
                let value = Value::new(kind, &data);
                let key = self.ensure(&path);
                key.values.insert(folded(&name), Some((name, value)));
            }
            Change::DeleteValue { path, name } => {
                self.ensure(&path).values.insert(folded(&name), None);
            }
            Change::DeleteKey { path } => {
                let key = self.ensure(&path);
                key.is_deleted = true;
                key.is_anew = true;
                key.values.clear();
            }
            Change::SetSecurity { .. } => {}
        }
    }

    fn ensure(&mut self, path: &str) -> &mut Changed {
        let mut above = path;
        while let Some((parent, _)) = parent_and_name(above) {
            if let Some(known) = self.changed.get_mut(&folded(parent)) {
                known.is_deleted = false;
            }
            above = parent;
        }
        let key = self.changed.entry(folded(path)).or_default();
        if key.name.is_empty() {
            key.name = path.rsplit('\\').next().unwrap_or_default().to_owned();
        }
        key.is_deleted = false;
        key
    }

    pub(crate) fn is_installed(&self, path: &str) -> bool {
        self.installed(path).is_some()
    }

    fn installed(&self, path: &str) -> Option<rikka_nt_hive::Key<'_>> {
        let below = path
            .get(..SOFTWARE.len())
            .filter(|start| start.eq_ignore_ascii_case(SOFTWARE));
        below?;
        let mut key = self.software.as_ref()?.root().ok()?;
        for name in path[SOFTWARE.len()..]
            .split('\\')
            .filter(|name| !name.is_empty())
        {
            key = key.subkey(name).ok()??;
        }
        Some(key)
    }

    fn left(&self, path: &str) -> Option<rikka_nt_hive::Key<'_>> {
        let mut at = Some(path);
        while let Some(path) = at {
            let known = self.changed.get(&folded(path));
            if known.is_some_and(|known| known.is_anew) {
                return None;
            }
            at = parent_and_name(path).map(|(parent, _)| parent);
        }
        self.installed(path)
    }

    #[must_use]
    pub fn subkeys(&self, path: &str) -> Vec<String> {
        let mut names = BTreeMap::new();
        for key in self
            .left(path)
            .and_then(|key| key.subkeys().ok())
            .unwrap_or_default()
        {
            if let Ok(name) = key.name() {
                names.insert(folded(&name), name);
            }
        }
        let prefix = format!("{}\\", folded(path));
        let changed = self.changed.range(prefix.clone()..);
        for (known, key) in changed.take_while(|(known, _)| known.starts_with(&prefix)) {
            let below = &known[prefix.len()..];
            match below.split_once('\\') {
                Some(_) => {}
                None if key.is_deleted => {
                    names.remove(below);
                }
                None => {
                    names.insert(below.to_owned(), key.name.clone());
                }
            }
        }
        names.into_values().collect()
    }

    /// The values of a key with their names.
    #[must_use]
    pub fn values(&self, path: &str) -> Vec<(String, Value)> {
        let mut values = BTreeMap::new();
        for value in self
            .left(path)
            .and_then(|key| key.values().ok())
            .unwrap_or_default()
        {
            let held = Value::new(value.kind, &value.data);
            values.insert(folded(&value.name), (value.name, held));
        }
        let changed = self.changed.get(&folded(path));
        for (name, value) in changed.iter().flat_map(|key| &key.values) {
            match value {
                Some(value) => values.insert(name.clone(), value.clone()),
                None => values.remove(name),
            };
        }
        values.into_values().collect()
    }

    #[must_use]
    pub fn value(&self, path: &str, name: &str) -> Option<Value> {
        let name = folded(name);
        let changed = self.changed.get(&folded(path));
        if let Some(value) = changed.and_then(|key| key.values.get(&name)) {
            return value.as_ref().map(|(_, value)| value.clone());
        }
        let values = self.left(path)?.values().ok()?;
        let value = values
            .into_iter()
            .find(|value| folded(&value.name) == name)?;
        Some(Value::new(value.kind, &value.data))
    }

    #[must_use]
    pub fn text(&self, path: &str, name: &str) -> Option<String> {
        self.value(path, name)?.text().map(str::to_owned)
    }

    pub(crate) fn changes_value(&self, path: &str, name: &str) -> bool {
        let changed = self.changed.get(&folded(path));
        changed.is_some_and(|key| key.values.contains_key(&folded(name)))
    }

    pub(crate) fn changed_below(&self, path: &str) -> Vec<String> {
        let prefix = format!("{}\\", folded(path));
        let changed = self.changed.range(prefix.clone()..);
        let mut names: Vec<_> = changed
            .take_while(|(known, _)| known.starts_with(&prefix))
            .filter(|(known, key)| !key.is_deleted && !known[prefix.len()..].contains('\\'))
            .map(|(_, key)| key.name.clone())
            .collect();
        names.dedup();
        names
    }
}
