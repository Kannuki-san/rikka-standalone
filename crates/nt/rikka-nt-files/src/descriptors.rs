use rikka_types::fnv1a;
use std::io;
use std::path::Path;

use crate::folded;

const MAGIC: [u8; 8] = *b"RKDESC\x01\0";
const ENTRY_LEN: usize = 12;

/// Who may use the files of an installation nobody changed. Nearly all of them
/// share a few descriptors, which are kept once.
#[derive(Debug, Default)]
pub struct Descriptors {
    descriptors: Vec<Vec<u8>>,
    files: Vec<(u64, u32)>,
}

/// Collects the descriptors of files.
#[derive(Debug)]
pub struct DescriptorsBuilder(Descriptors);

fn digest(path: &str) -> u64 {
    fnv1a(folded(path.trim_matches('\\')).as_bytes())
}

impl Descriptors {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = std::fs::read(path)?;
        Self::decode(&bytes).ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut rest = bytes.strip_prefix(&MAGIC)?;
        let number = |rest: &mut &[u8]| {
            let (number, after) = rest.split_first_chunk()?;
            *rest = after;
            Some(u32::from_le_bytes(*number) as usize)
        };
        let mut descriptors = Vec::new();
        for _ in 0..number(&mut rest)? {
            let len = number(&mut rest)?;
            let (descriptor, after) = rest.split_at_checked(len)?;
            descriptors.push(descriptor.to_vec());
            rest = after;
        }
        let (files, []) = rest.as_chunks::<ENTRY_LEN>() else {
            return None;
        };
        let files = files.iter().filter_map(|entry| {
            let (digest, place) = entry.split_first_chunk()?;
            let place = place.try_into().ok()?;
            Some((u64::from_le_bytes(*digest), u32::from_le_bytes(place)))
        });
        Some(Self {
            descriptors,
            files: files.collect(),
        })
    }

    /// The self-relative `SECURITY_DESCRIPTOR` of a file, whose path is
    /// relative to the drive and separated by backslashes.
    pub fn find(&self, path: &str) -> Option<&[u8]> {
        let digest = digest(path);
        let at = self
            .files
            .binary_search_by_key(&digest, |(digest, _)| *digest)
            .ok()?;
        let (_, place) = self.files[at];
        self.descriptors.get(place as usize).map(Vec::as_slice)
    }
}

impl DescriptorsBuilder {
    /// Starts with the descriptors files will refer to.
    pub fn new(descriptors: Vec<Vec<u8>>) -> Self {
        Self(Descriptors {
            descriptors,
            files: Vec::new(),
        })
    }

    pub fn add(&mut self, path: &str, descriptor: usize) {
        self.0.files.push((digest(path), descriptor as u32));
    }

    pub fn save(mut self, path: &Path) -> io::Result<()> {
        self.0.files.sort_unstable();
        self.0.files.dedup_by_key(|(digest, _)| *digest);
        let Descriptors { descriptors, files } = self.0;
        let mut bytes = MAGIC.to_vec();
        bytes.extend((descriptors.len() as u32).to_le_bytes());
        for descriptor in descriptors {
            bytes.extend((descriptor.len() as u32).to_le_bytes());
            bytes.extend(descriptor);
        }
        for (digest, place) in files {
            bytes.extend(digest.to_le_bytes());
            bytes.extend(place.to_le_bytes());
        }
        rikka_fs::replace(path, bytes)
    }
}
