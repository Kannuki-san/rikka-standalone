use rikka_fs::ReadAt;

use crate::error::{Damaged, Error, Result};
use crate::fields::Fields;
use crate::header::{Compression, Resource};
use crate::huffman::Decoder;
use crate::lzms::Lzms;
use crate::lzx::Lzx;
use crate::xpress;

const LARGEST_CHUNK: u32 = 1 << 30;
const MOST_CHUNKS: usize = 1 << 28;

#[derive(Debug, Default)]
pub(crate) struct Decompressor {
    lzx: Option<(usize, Box<Lzx>)>,
    lzms: Lzms,
    xpress: Decoder,
    input: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct Format {
    compression: Compression,
    chunk_size: usize,
}

impl Decompressor {
    fn decompress(&mut self, format: Format, output: &mut [u8]) -> Result<(), Damaged> {
        let input = &self.input;
        match format.compression {
            Compression::None => Err(Damaged),
            Compression::Xpress => xpress::decompress(&mut self.xpress, input, output),
            Compression::Lzms => self.lzms.decompress(input, output),
            Compression::Lzx => {
                let size = format.chunk_size;
                let lzx = match self.lzx.take() {
                    Some((known, lzx)) if known == size => lzx,
                    _ => Box::new(Lzx::new(size).ok_or(Damaged)?),
                };
                let (_, lzx) = self.lzx.insert((size, lzx));
                lzx.decompress(input, output)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Chunks {
    format: Format,
    len: u64,
    starts: Vec<u64>,
}

fn format(compression: Compression, chunk_size: u32) -> Result<Format> {
    if !chunk_size.is_power_of_two() || chunk_size > LARGEST_CHUNK {
        return Err(Error::Damaged("size of chunks"));
    }
    Ok(Format {
        compression,
        chunk_size: chunk_size as usize,
    })
}

fn count(len: u64, chunk_size: usize, most: usize) -> Result<usize> {
    let count = len.div_ceil(chunk_size as u64);
    usize::try_from(count)
        .ok()
        .filter(|count| *count <= most)
        .ok_or(Error::Damaged("length of a resource"))
}

impl Chunks {
    pub(crate) fn read(
        source: &impl ReadAt,
        resource: Resource,
        compression: Compression,
        chunk_size: u32,
    ) -> Result<Self> {
        let format = format(compression, chunk_size)?;
        let count = count(resource.original, format.chunk_size, MOST_CHUNKS)?;
        let is_long = resource.original > u64::from(u32::MAX);
        let entry_len = if is_long { 8 } else { 4 };
        let mut table = vec![0; count.saturating_sub(1) * entry_len];
        source
            .read_exact_at(&mut table, resource.offset)
            .map_err(Error::Read)?;
        let first = resource.offset + table.len() as u64;
        let offsets = table.chunks_exact(entry_len).map(|entry| match is_long {
            true => Fields(entry).u64(0),
            false => Fields(entry).u32(0).into(),
        });
        let mut starts = vec![first];
        starts.extend(offsets.map(|offset| first.saturating_add(offset)));
        starts.push(resource.offset.saturating_add(resource.stored));
        Self::new(format, resource.original, starts)
    }

    pub(crate) fn read_solid(
        source: &impl ReadAt,
        resource: Resource,
        most: usize,
    ) -> Result<Self> {
        const HEAD_LEN: usize = 16;
        const ENTRY_LEN: usize = 4;
        let mut head = [0; HEAD_LEN];
        source
            .read_exact_at(&mut head, resource.offset)
            .map_err(Error::Read)?;
        let head = Fields(&head);
        let compression = match head.u32(12) {
            0 => Compression::None,
            1 => Compression::Xpress,
            2 => Compression::Lzx,
            3 => Compression::Lzms,
            _ => return Err(Error::Unsupported("unknown compression")),
        };
        let format = format(compression, head.u32(8))?;
        let len = head.u64(0);
        let mut table = vec![0; count(len, format.chunk_size, most)? * ENTRY_LEN];
        let table_at = resource.offset + HEAD_LEN as u64;
        source
            .read_exact_at(&mut table, table_at)
            .map_err(Error::Read)?;
        let mut starts = vec![table_at + table.len() as u64];
        for entry in table.as_chunks::<ENTRY_LEN>().0 {
            starts.push(starts[starts.len() - 1] + u64::from(Fields(entry).u32(0)));
        }
        Self::new(format, len, starts)
    }

    fn new(format: Format, len: u64, starts: Vec<u64>) -> Result<Self> {
        let chunks = Self {
            format,
            len,
            starts,
        };
        let is_sound = (0..chunks.count()).all(|index| {
            let stored = chunks.starts[index + 1].checked_sub(chunks.starts[index]);
            stored.is_some_and(|stored| stored <= chunks.len_of(index) as u64)
        });
        if is_sound {
            Ok(chunks)
        } else {
            Err(Error::Damaged("table of chunks"))
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.starts.len() - 1
    }

    pub(crate) fn start(&self) -> u64 {
        self.starts[0]
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(crate) fn chunk_size(&self) -> usize {
        self.format.chunk_size
    }

    fn len_of(&self, index: usize) -> usize {
        let start = index as u64 * self.format.chunk_size as u64;
        self.len
            .saturating_sub(start)
            .min(self.format.chunk_size as u64) as usize
    }

    pub(crate) fn load(
        &self,
        source: &impl ReadAt,
        index: usize,
        decompressor: &mut Decompressor,
        output: &mut Vec<u8>,
    ) -> Result<()> {
        let start = self.starts[index];
        let stored = (self.starts[index + 1] - start) as usize;
        let len = self.len_of(index);
        output.resize(len, 0);
        if stored == len {
            return source.read_exact_at(output, start).map_err(Error::Read);
        }
        decompressor.input.resize(stored, 0);
        source
            .read_exact_at(&mut decompressor.input, start)
            .map_err(Error::Read)?;
        decompressor
            .decompress(self.format, output)
            .map_err(|Damaged| Error::Damaged("compressed data"))
    }
}
