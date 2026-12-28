//! The file that holds what programs changed in a registry since its hives
//! were made: a header, and one record for every change.

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::FileExt as _;
use std::path::Path;

pub const MAGIC: [u8; 8] = *b"RKREG\x01\0\0";
/// The name of the file.
pub const NAME: &str = "registry.journal";
/// Where the header tells how much of the file counts.
pub const LEN_AT: usize = 8;
pub const FIRST_RECORD: u64 = 16;
const IS_VOLATILE: u8 = 1;

/// One change of the registry; paths are full.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A key; a volatile one lasts until no program of the session runs.
    CreateKey {
        path: String,
        is_volatile: bool,
        class: String,
    },
    DeleteKey {
        path: String,
    },
    SetValue {
        path: String,
        name: String,
        kind: u32,
        data: Vec<u8>,
    },
    DeleteValue {
        path: String,
        name: String,
    },
    /// Who may use a key, as a `SECURITY_DESCRIPTOR` in one piece.
    SetSecurity {
        path: String,
        descriptor: Vec<u8>,
    },
}

impl Change {
    pub fn encode(&self) -> Vec<u8> {
        let (operation, flags, kind, path, name, data): (u8, u8, u32, &str, &str, &[u8]) =
            match self {
                Self::CreateKey {
                    path,
                    is_volatile,
                    class,
                } => (
                    0,
                    if *is_volatile { IS_VOLATILE } else { 0 },
                    0,
                    path,
                    "",
                    class.as_bytes(),
                ),
                Self::DeleteKey { path } => (1, 0, 0, path, "", &[]),
                Self::SetValue {
                    path,
                    name,
                    kind,
                    data,
                } => (2, 0, *kind, path, name, data),
                Self::DeleteValue { path, name } => (3, 0, 0, path, name, &[]),
                Self::SetSecurity { path, descriptor } => (4, 0, 0, path, "", descriptor),
            };
        let mut bytes = vec![0; 4];
        bytes.extend([operation, flags]);
        bytes.extend(kind.to_le_bytes());
        for part in [path.as_bytes(), name.as_bytes(), data] {
            bytes.extend((part.len() as u32).to_le_bytes());
            bytes.extend(part);
        }
        let len = bytes.len() as u32;
        bytes[..4].copy_from_slice(&len.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<(Self, usize)> {
        let number = |at: usize| {
            let bytes = bytes.get(at..at + 4)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?) as usize)
        };
        let len = number(0)?;
        let (operation, flags) = (*bytes.get(4)?, *bytes.get(5)?);
        let kind = number(6)? as u32;
        let mut at = 10;
        let mut part = || {
            let len = number(at)?;
            let part = bytes.get(at + 4..(at + 4).checked_add(len)?)?;
            at += 4 + len;
            Some(part)
        };
        let path = String::from_utf8(part()?.to_vec()).ok()?;
        let name = String::from_utf8(part()?.to_vec()).ok()?;
        let data = part()?.to_vec();
        let change = match operation {
            0 => Self::CreateKey {
                path,
                is_volatile: flags & IS_VOLATILE != 0,
                class: String::from_utf8(data).ok()?,
            },
            1 => Self::DeleteKey { path },
            2 => Self::SetValue {
                path,
                name,
                kind,
                data,
            },
            3 => Self::DeleteValue { path, name },
            4 => Self::SetSecurity {
                path,
                descriptor: data,
            },
            _ => return None,
        };
        (at == len).then_some((change, len))
    }

    pub fn path(&self) -> &str {
        match self {
            Self::CreateKey { path, .. }
            | Self::DeleteKey { path }
            | Self::SetValue { path, .. }
            | Self::DeleteValue { path, .. }
            | Self::SetSecurity { path, .. } => path,
        }
    }
}

/// The part of a journal that holds changes.
pub fn records(journal: &[u8]) -> &[u8] {
    let end = journal
        .strip_prefix(&MAGIC)
        .and_then(|rest| rest.first_chunk().copied())
        .map_or(FIRST_RECORD, u64::from_le_bytes);
    let end = journal.len().min(end as usize);
    journal.get(FIRST_RECORD as usize..end).unwrap_or_default()
}

/// The changes records hold, up to where a crash cut them off.
pub fn decode_all(records: &[u8]) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut rest = records;
    while let Some((change, len)) = Change::decode(rest) {
        changes.push(change);
        rest = &rest[len..];
    }
    changes
}

/// Adds changes to a journal no session has open.
pub fn append(path: &Path, changes: &[Change]) -> io::Result<()> {
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut header = [0; FIRST_RECORD as usize];
    file.read_exact_at(&mut header, 0)?;
    let end = header
        .strip_prefix(&MAGIC)
        .and_then(|end| end.first_chunk().copied())
        .map(u64::from_le_bytes)
        .ok_or(io::ErrorKind::InvalidData)?;
    let bytes: Vec<u8> = changes.iter().flat_map(Change::encode).collect();
    file.write_all_at(&bytes, end)?;
    file.write_all_at(&(end + bytes.len() as u64).to_le_bytes(), LEN_AT as u64)?;
    file.sync_data()
}
