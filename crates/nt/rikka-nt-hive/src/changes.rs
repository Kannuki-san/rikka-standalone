//! The hive long journals are joined to: only the keys that changed since the
//! installation, each with what it hides of the one there.

use std::collections::BTreeSet;

use crate::{Change, Key, Result};

/// The name of the file.
pub const NAME: &str = "registry.changes";
/// The value that tells what a key hides of the installation; no program can
/// have made one of this name.
pub const MARKS: &str = "\0rikka";

/// What a key says of the same key of the installation besides its values: what
/// it hides, by folded names, and who may use it.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    /// Whether it hides everything.
    pub is_new: bool,
    pub subkeys: BTreeSet<String>,
    pub values: BTreeSet<String>,
    /// A `SECURITY_DESCRIPTOR` in one piece, if programs gave it any.
    pub security: Option<Vec<u8>>,
}

impl Marks {
    const SUBKEY: u8 = 0;
    const VALUE: u8 = 1;
    const SECURITY: u8 = 2;

    /// The bytes of the value that holds them, if there is anything to hold.
    #[must_use]
    pub fn encode(&self) -> Option<Vec<u8>> {
        let hides = self.is_new || !self.subkeys.is_empty() || !self.values.is_empty();
        if !hides && self.security.is_none() {
            return None;
        }
        let mut bytes = vec![self.is_new.into()];
        let subkeys = self
            .subkeys
            .iter()
            .map(|name| (Self::SUBKEY, name.as_bytes()));
        let values = self
            .values
            .iter()
            .map(|name| (Self::VALUE, name.as_bytes()));
        let security = self.security.iter();
        let security = security.map(|descriptor| (Self::SECURITY, descriptor.as_slice()));
        for (kind, part) in subkeys.chain(values).chain(security) {
            bytes.push(kind);
            bytes.extend((part.len() as u32).to_le_bytes());
            bytes.extend(part);
        }
        Some(bytes)
    }

    /// Those of a key.
    ///
    /// # Errors
    ///
    /// Fails when the hive is damaged.
    pub fn of(key: &Key<'_>) -> Result<Self> {
        let marks = key.value(MARKS)?;
        Ok(marks
            .map(|value| Self::decode(&value.data))
            .unwrap_or_default())
    }

    fn decode(bytes: &[u8]) -> Self {
        let mut marks = Self::default();
        let Some((is_new, mut rest)) = bytes.split_first() else {
            return marks;
        };
        marks.is_new = *is_new != 0;
        while let Some((kind, after)) = rest.split_first()
            && let Some((len, after)) = after.split_first_chunk()
            && let Some((part, after)) = after.split_at_checked(u32::from_le_bytes(*len) as usize)
        {
            let name = || String::from_utf8_lossy(part).into_owned();
            match *kind {
                Self::SUBKEY => _ = marks.subkeys.insert(name()),
                Self::VALUE => _ = marks.values.insert(name()),
                _ => marks.security = Some(part.to_vec()),
            }
            rest = after;
        }
        marks
    }
}

/// The changes that lead from the installation to what a hive of changes holds,
/// given its root.
///
/// # Errors
///
/// Fails when the hive is damaged.
pub fn all(root: &Key<'_>) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    collect(root, "\\REGISTRY", &mut changes)?;
    Ok(changes)
}

fn collect(key: &Key<'_>, path: &str, changes: &mut Vec<Change>) -> Result<()> {
    let marks = Marks::of(key)?;
    let path = path.to_owned();
    if marks.is_new {
        changes.push(Change::DeleteKey { path: path.clone() });
    }
    changes.push(Change::CreateKey {
        path: path.clone(),
        is_volatile: false,
        class: key.class()?.unwrap_or_default(),
    });
    for name in marks.subkeys {
        let path = format!("{path}\\{name}");
        changes.push(Change::DeleteKey { path });
    }
    for name in marks.values {
        let path = path.clone();
        changes.push(Change::DeleteValue { path, name });
    }
    if let Some(descriptor) = marks.security {
        let path = path.clone();
        changes.push(Change::SetSecurity { path, descriptor });
    }
    for value in key.values()? {
        if value.name != MARKS {
            changes.push(Change::SetValue {
                path: path.clone(),
                name: value.name,
                kind: value.kind,
                data: value.data.into_owned(),
            });
        }
    }
    for below in key.subkeys()? {
        let path = format!("{path}\\{}", below.name()?);
        collect(&below, &path, changes)?;
    }
    Ok(())
}
