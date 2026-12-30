use std::io::{Read, Seek, SeekFrom};
use std::ops::ControlFlow;

use rikka_tar::{EntryType, Member};

use crate::encoding;
use crate::entry::{Entry, EntryKind};
use crate::error::{Error, Result};
use crate::password::Password;
use crate::path;
use crate::reader::{EntrySink, MAX_ENTRIES, ReaderBackend};
use crate::stream::StreamCompression;
use crate::timestamp;

const MOST_NAME_BYTES: usize = 256 * 1024 * 1024;

pub(crate) struct TarReader<R: Read + Seek> {
    source: R,
    compression: Option<StreamCompression>,
    entries: Vec<Entry>,
    positions: Vec<Option<u64>>,
}

impl<R: Read + Seek> TarReader<R> {
    pub(crate) fn new(
        mut source: R,
        compression: Option<StreamCompression>,
    ) -> Result<TarReader<R>> {
        let mut entries = Vec::new();
        let mut positions = Vec::new();
        let mut name_bytes = 0;

        for_each_member(&mut source, compression, |_, member| {
            if entries.len() == MAX_ENTRIES {
                return Err(Error::Unsupported(format!(
                    "more than {MAX_ENTRIES} entries"
                )));
            }
            let entry = read_entry(member);
            name_bytes += entry.name.len() + entry.link_target.as_ref().map_or(0, String::len);
            if name_bytes > MOST_NAME_BYTES {
                return Err(Error::Unsupported(format!(
                    "names longer than {MOST_NAME_BYTES} bytes together"
                )));
            }
            positions.push(match member.header().entry_type() {
                EntryType::GNUSparse => None,
                _ => Some(member.raw_file_position()),
            });
            entries.push(entry);
            Ok(ControlFlow::Continue(()))
        })?;

        Ok(TarReader {
            source,
            compression,
            entries,
            positions,
        })
    }
}

impl<R: Read + Seek> ReaderBackend for TarReader<R> {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn read_entries(
        &mut self,
        indices: &[usize],
        _password: &Password,
        each: &mut EntrySink<'_>,
    ) -> Result<()> {
        let stored: Option<Vec<u64>> = match self.compression {
            None => indices.iter().map(|&index| self.positions[index]).collect(),
            Some(_) => None,
        };
        if let Some(stored) = stored {
            for (&index, position) in indices.iter().zip(stored) {
                self.source.seek(SeekFrom::Start(position))?;
                let mut data = (&mut self.source).take(self.entries[index].size);
                each(index, &mut data)?;
            }
            return Ok(());
        }

        let mut remaining = indices.iter().copied().peekable();
        if remaining.peek().is_none() {
            return Ok(());
        }
        for_each_member(&mut self.source, self.compression, |position, member| {
            if remaining.next_if_eq(&position).is_some() {
                each(position, member)?;
            }
            Ok(match remaining.peek() {
                Some(_) => ControlFlow::Continue(()),
                None => ControlFlow::Break(()),
            })
        })
    }
}

fn for_each_member<R: Read + Seek>(
    source: &mut R,
    compression: Option<StreamCompression>,
    visit: impl FnMut(usize, &mut Member<'_, '_>) -> Result<ControlFlow<()>>,
) -> Result<()> {
    match compression {
        None => rikka_tar::visit_stored(source, visit),
        Some(compression) => {
            source.rewind()?;
            rikka_tar::visit_decoded(compression.decoder(source)?, visit)
        }
    }
}

fn read_entry(entry: &Member<'_, '_>) -> Entry {
    let header = entry.header();

    let kind = match header.entry_type() {
        EntryType::Directory => EntryKind::Directory,
        EntryType::Symlink => EntryKind::Symlink,
        EntryType::Link => EntryKind::HardLink,
        EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => EntryKind::File,
        _ => EntryKind::Special,
    };

    let mut archive_entry = Entry::new(
        path::normalize(&encoding::decode_name(&entry.path_bytes())),
        kind,
    );
    archive_entry.link_target = entry
        .link_name_bytes()
        .map(|target| encoding::decode_name(&target));
    archive_entry.size = entry.size();
    archive_entry.mode = header.mode().ok();
    archive_entry.modified = header
        .mtime()
        .ok()
        .and_then(|seconds| i64::try_from(seconds).ok())
        .map(timestamp::from_unix_seconds);
    archive_entry
}
