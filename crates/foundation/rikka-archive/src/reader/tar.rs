use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::ControlFlow;
use std::rc::Rc;

use tar::EntryType;

use crate::encoding;
use crate::entry::{Entry, EntryKind};
use crate::error::{Error, Result};
use crate::password::Password;
use crate::path;
use crate::reader::{EntrySink, MAX_ENTRIES, ReaderBackend, Source};
use crate::stream::StreamCompression;
use crate::timestamp;

const LONGEST_HEADERS: u64 = 16 * 1024 * 1024;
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
    mut visit: impl FnMut(usize, &mut tar::Entry<'_, TarStream<'_>>) -> Result<ControlFlow<()>>,
) -> Result<()> {
    let readable = Rc::new(Cell::new(0));
    let mut archive = tar::Archive::new(TarStream {
        data: TarData::open(source, compression)?,
        readable: Rc::clone(&readable),
    });
    let mut members = archive.entries_with_seek()?;

    for position in 0.. {
        readable.set(LONGEST_HEADERS);
        let Some(member) = members.next() else {
            break;
        };
        readable.set(u64::MAX);
        if visit(position, &mut member?)?.is_break() {
            break;
        }
    }
    Ok(())
}

struct TarStream<'a> {
    data: TarData<'a>,
    readable: Rc<Cell<u64>>,
}

enum TarData<'a> {
    Stored {
        source: &'a mut dyn Source,
        length: u64,
    },
    Compressed {
        decoder: Box<dyn Read + 'a>,
        position: u64,
    },
}

impl<'a> TarData<'a> {
    fn open<R: Read + Seek>(
        source: &'a mut R,
        compression: Option<StreamCompression>,
    ) -> Result<TarData<'a>> {
        let length = source.seek(SeekFrom::End(0))?;
        source.rewind()?;
        Ok(match compression {
            None => TarData::Stored { source, length },
            Some(compression) => TarData::Compressed {
                decoder: compression.decoder(source)?,
                position: 0,
            },
        })
    }
}

impl Read for TarStream<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let readable = self.readable.get();
        if readable == 0 && !buffer.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the headers of a tar entry are too long",
            ));
        }
        let most = usize::try_from(readable).map_or(buffer.len(), |most| most.min(buffer.len()));
        let count = match &mut self.data {
            TarData::Stored { source, .. } => source.read(&mut buffer[..most])?,
            TarData::Compressed { decoder, position } => {
                let count = decoder.read(&mut buffer[..most])?;
                *position += count as u64;
                count
            }
        };
        self.readable.set(readable - count as u64);
        Ok(count)
    }
}

impl Seek for TarStream<'_> {
    fn seek(&mut self, target: SeekFrom) -> io::Result<u64> {
        match (&mut self.data, target) {
            (TarData::Stored { source, length }, _) => {
                let position = source.seek(target)?;
                if position > *length {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                Ok(position)
            }
            (TarData::Compressed { decoder, position }, SeekFrom::Current(ahead)) => {
                let ahead = u64::try_from(ahead).map_err(|_| io::ErrorKind::Unsupported)?;
                let skipped = io::copy(&mut decoder.take(ahead), &mut io::sink())?;
                if skipped < ahead {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                *position += skipped;
                Ok(*position)
            }
            (TarData::Compressed { .. }, _) => Err(io::ErrorKind::Unsupported.into()),
        }
    }
}

fn read_entry<R: Read>(entry: &tar::Entry<'_, R>) -> Entry {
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
