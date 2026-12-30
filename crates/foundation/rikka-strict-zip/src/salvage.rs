use std::collections::{BTreeMap, BTreeSet};

use crate::archive::Limits;
use crate::packed::unpack;
use crate::record::{
    CENTRAL_BYTES, CENTRAL_SIGNATURE, Entry, LOCAL_BYTES, LOCAL_SIGNATURE, Method, u16_at, u32_at,
};

const RECORDS_PER_ENTRY: u64 = 2;
const MOST_EXPANSION: u64 = 1032;

/// What is left of a damaged archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recovered {
    /// Entries whose bytes still match their checksum.
    pub intact: BTreeMap<String, Vec<u8>>,
    /// Names whose bytes are gone.
    pub lost: Vec<String>,
}

/// Collects every entry that still unpacks to its checksum, from local headers and from
/// whatever remains of the directory. Entries beyond the limits count as lost, and nothing is
/// looked for beyond the longest file they allow.
#[must_use]
pub fn salvage(file: &[u8], limits: &Limits) -> Recovered {
    let longest = usize::try_from(limits.max_file_bytes).unwrap_or(usize::MAX);
    let file = &file[..file.len().min(longest)];
    let mut search = Search {
        file,
        intact: BTreeMap::new(),
        lost: BTreeSet::new(),
        room: limits.max_total_bytes,
        work: limits.max_total_bytes.saturating_mul(RECORDS_PER_ENTRY),
        max_entries: limits.max_entries,
    };
    let mut place = 0;
    while let Some(found) = next(file, place) {
        place = found.at + LOCAL_SIGNATURE.len();
        if let Some(entry) = found.record(file)
            && search.recover(&entry)
        {
            place = match found.kind {
                Kind::Local => entry.end() as usize,
                Kind::Central => found.at + CENTRAL_BYTES,
            };
        }
    }
    let Search { intact, lost, .. } = search;
    Recovered {
        lost: lost
            .into_iter()
            .filter(|name| !intact.contains_key(name))
            .collect(),
        intact,
    }
}

struct Search<'a> {
    file: &'a [u8],
    intact: BTreeMap<String, Vec<u8>>,
    lost: BTreeSet<String>,
    room: u64,
    work: u64,
    max_entries: usize,
}

impl Search<'_> {
    fn recover(&mut self, entry: &Entry) -> bool {
        if self.intact.contains_key(entry.name()) {
            return false;
        }
        match self.unpacked(entry) {
            Some(bytes) => {
                self.room -= bytes.len() as u64;
                self.intact.insert(entry.name().to_owned(), bytes);
                true
            }
            None => {
                if self.lost.len() < self.max_entries {
                    self.lost.insert(entry.name().to_owned());
                }
                false
            }
        }
    }

    fn unpacked(&mut self, entry: &Entry) -> Option<Vec<u8>> {
        let packed = self
            .file
            .get(entry.data_offset() as usize..entry.end() as usize)?;
        if entry.len() > self.room || self.intact.len() >= self.max_entries {
            return None;
        }
        let held = packed.len() as u64;
        let work = match entry.method() {
            Method::Stored => held,
            Method::Deflated => held
                .saturating_mul(MOST_EXPANSION)
                .min(entry.len())
                .max(held),
        };
        self.work = self.work.checked_sub(work)?;
        unpack(entry, packed.to_vec()).ok()
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Local,
    Central,
}

struct Found {
    at: usize,
    kind: Kind,
}

impl Found {
    fn record(&self, file: &[u8]) -> Option<Entry> {
        let record = &file[self.at..];
        let (length, shared, offset) = match self.kind {
            Kind::Local => (LOCAL_BYTES, 4, u32::try_from(self.at).ok()?),
            Kind::Central => {
                let header = record.get(..CENTRAL_BYTES)?;
                (CENTRAL_BYTES, 6, u32_at(header, 42))
            }
        };
        let header = record.get(..length)?;
        let name_len = usize::from(u16_at(header, shared + 22));
        let name = record.get(length..length + name_len)?;
        Entry::from_shared(&header[shared..], name, offset).ok()
    }
}

fn next(file: &[u8], from: usize) -> Option<Found> {
    file.get(from..)?
        .windows(LOCAL_SIGNATURE.len())
        .position(|window| window == LOCAL_SIGNATURE || window == CENTRAL_SIGNATURE)
        .map(|distance| {
            let at = from + distance;
            Found {
                at,
                kind: match file[at..].starts_with(&LOCAL_SIGNATURE) {
                    true => Kind::Local,
                    false => Kind::Central,
                },
            }
        })
}
