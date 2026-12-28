/// What happened to a file: `USN_REASON_*`.
pub mod reason {
    pub const DATA_OVERWRITE: u32 = 0x1;
    pub const DATA_TRUNCATION: u32 = 0x4;
    pub const FILE_CREATE: u32 = 0x100;
    pub const FILE_DELETE: u32 = 0x200;
    pub const RENAME_OLD_NAME: u32 = 0x1000;
    pub const RENAME_NEW_NAME: u32 = 0x2000;
    pub const BASIC_INFO_CHANGE: u32 = 0x8000;
    pub const CLOSE: u32 = 0x8000_0000;
}

/// A change of a file.
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub file: u64,
    pub folder: u64,
    pub time: u64,
    /// All that happened since the file was last closed.
    pub reason: u32,
    pub attributes: u32,
    pub name: &'a str,
}

#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) number: u64,
    pub(crate) reason: u32,
    pub(crate) file: u64,
    folder: u64,
    time: u64,
    attributes: u32,
    name: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Version {
    Second,
    Third,
}

impl Record {
    pub(crate) fn new(number: u64, change: &Change<'_>) -> Self {
        Self {
            number,
            reason: change.reason,
            file: change.file,
            folder: change.folder,
            time: change.time,
            attributes: change.attributes,
            name: change
                .name
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }

    pub(crate) fn len(&self, version: Version) -> usize {
        const ALIGNMENT: usize = 8;
        let head = match version {
            Version::Second => 0x3c,
            Version::Third => 0x4c,
        };
        (head + self.name.len()).next_multiple_of(ALIGNMENT)
    }

    pub(crate) fn write(&self, version: Version, to: &mut Vec<u8>) {
        let start = to.len();
        let len = self.len(version);
        let (major, name_at): (u16, u16) = match version {
            Version::Second => (2, 0x3c),
            Version::Third => (3, 0x4c),
        };
        to.extend((len as u32).to_le_bytes());
        to.extend(major.to_le_bytes());
        to.extend(0u16.to_le_bytes());
        for number in [self.file, self.folder] {
            to.extend(number.to_le_bytes());
            if version == Version::Third {
                to.extend(0u64.to_le_bytes());
            }
        }
        to.extend(self.number.to_le_bytes());
        to.extend(self.time.to_le_bytes());
        for field in [self.reason, 0, 0, self.attributes] {
            to.extend(field.to_le_bytes());
        }
        to.extend((self.name.len() as u16).to_le_bytes());
        to.extend(name_at.to_le_bytes());
        to.extend(&self.name);
        to.resize(start + len, 0);
    }
}
