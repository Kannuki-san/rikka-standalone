use std::io::{self, Write};

use rikka_fs::ReadAt;

use crate::blob::{ENTRY_LEN, Entry, parse_entries, read_plain, read_table};
use crate::description::{decode, encode};
use crate::error::{Error, Result};
use crate::header::{HEADER_LEN, Header, Part, Resource, kind};

const COPIED_AT_ONCE: usize = 1024 * 1024;
const LARGEST_XML: u64 = 64 << 20;
const TOTAL_BYTES_OPEN: &str = "<TOTALBYTES>";
const TOTAL_BYTES_CLOSE: &str = "</TOTALBYTES>";

/// How a file of Windows images is cut into parts.
#[derive(Debug)]
pub struct Split {
    header: Header,
    xml: String,
    parts: Vec<Vec<Entry>>,
}

/// The name of a part of `stem`, the first of which is 1.
#[must_use]
pub fn swm_name(stem: &str, part: u16) -> String {
    match part {
        1 => format!("{stem}.swm"),
        part => format!("{stem}{part}.swm"),
    }
}

fn assign(entries: Vec<Entry>, limit: u64) -> Vec<Vec<Entry>> {
    let (mut current, mut contents): (Vec<_>, Vec<_>) =
        entries.into_iter().partition(Entry::is_metadata);
    contents.sort_by_key(|entry| entry.resource.offset);
    let stored = |entry: &Entry| entry.resource.stored;
    let mut len = HEADER_LEN as u64 + current.iter().map(stored).sum::<u64>();
    let mut parts = Vec::new();
    for entry in contents {
        if !current.is_empty() && len + stored(&entry) > limit {
            parts.push(std::mem::take(&mut current));
            len = HEADER_LEN as u64;
        }
        len += stored(&entry);
        current.push(entry);
    }
    if !current.is_empty() || parts.is_empty() {
        parts.push(current);
    }
    parts
}

fn with_total_bytes(xml: &str, total: u64) -> Vec<u8> {
    let places = (xml.find(TOTAL_BYTES_OPEN), xml.find(TOTAL_BYTES_CLOSE));
    let (Some(open), Some(close)) = places else {
        return encode(xml);
    };
    if close < open {
        return encode(xml);
    }
    let (before, after) = (&xml[..open], &xml[close..]);
    encode(&format!("{before}{TOTAL_BYTES_OPEN}{total}{after}"))
}

impl Split {
    /// Plans parts of at most `limit` bytes of contents each.
    pub fn plan(source: &impl ReadAt, limit: u64) -> Result<Self> {
        let header = Header::read(source)?;
        let entries = parse_entries(&read_table(source, header.blobs)?)?;
        if entries.iter().any(|entry| entry.resource.is(kind::SOLID)) {
            return Err(Error::Unsplittable("its contents are compressed as one"));
        }
        let is_too_long = |entry: &Entry| entry.resource.stored + HEADER_LEN as u64 > limit;
        if entries.iter().any(is_too_long) {
            return Err(Error::Unsplittable("a file is larger than one part"));
        }
        let xml = decode(&read_plain(source, header.xml, LARGEST_XML)?)?;
        let parts = assign(entries, limit);
        if u16::try_from(parts.len()).is_err() {
            return Err(Error::Unsplittable("too many parts"));
        }
        Ok(Self { header, xml, parts })
    }

    /// Writes all parts to what `open` gives for their numbers. `copied` hears
    /// how much of the contents is done, and may end it all.
    pub fn write<W: Write, E: From<Error>>(
        &self,
        source: &impl ReadAt,
        mut open: impl FnMut(u16) -> io::Result<W>,
        mut copied: impl FnMut(u64) -> Result<(), E>,
    ) -> Result<Vec<W>, E> {
        let total = self.parts.len() as u16;
        let mut buffer = vec![0; COPIED_AT_ONCE];
        let mut done = 0;
        let mut finished = Vec::with_capacity(self.parts.len());
        for (number, entries) in (1..=total).zip(&self.parts) {
            let (header, ending) = self.describe(number, total, entries);
            let mut out = open(number).map_err(Error::Write)?;
            out.write_all(&header).map_err(Error::Write)?;
            for Entry { resource, .. } in entries {
                let mut at = 0;
                while at < resource.stored {
                    let len = (resource.stored - at).min(buffer.len() as u64) as usize;
                    let piece = &mut buffer[..len];
                    source
                        .read_exact_at(piece, resource.offset + at)
                        .map_err(Error::Read)?;
                    out.write_all(piece).map_err(Error::Write)?;
                    at += len as u64;
                    copied(done + at)?;
                }
                done += resource.stored;
            }
            out.write_all(&ending).map_err(Error::Write)?;
            out.flush().map_err(Error::Write)?;
            finished.push(out);
        }
        Ok(finished)
    }

    fn describe(&self, number: u16, total: u16, entries: &[Entry]) -> (Vec<u8>, Vec<u8>) {
        let header = &self.header;
        let mut offset = HEADER_LEN as u64;
        let mut table = Vec::with_capacity(entries.len() * ENTRY_LEN);
        let mut metadata = Vec::new();
        for entry in entries {
            let moved = Resource {
                offset,
                ..entry.resource
            };
            if entry.is_metadata() {
                metadata.push(moved);
            }
            table.extend(entry.encode(moved, number));
            offset += moved.stored;
        }
        let boot_image = header.boot_image.checked_sub(1);
        let boot_metadata = boot_image
            .filter(|_| number == 1)
            .and_then(|index| metadata.get(index as usize).copied());
        let blobs = Resource::uncompressed(header.blobs.flags, offset, table.len() as u64);
        offset += table.len() as u64;
        let xml = with_total_bytes(&self.xml, offset);
        let head = header.encode_part(Part {
            number,
            total,
            blobs,
            xml: Resource::uncompressed(header.xml.flags, offset, xml.len() as u64),
            boot_metadata: boot_metadata.unwrap_or_default(),
        });
        table.extend(xml);
        (head.to_vec(), table)
    }
}
