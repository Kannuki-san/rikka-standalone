use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Weak};

use rikka_fs::ReadAt;
use rikka_sync::Mutex;
use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::blob::{Entry, Hash, parse_entries, read_plain, read_table};
use crate::chunks::{Chunks, Decompressor};
use crate::description::ImageDescription;
use crate::error::{Error, Result};
use crate::header::{Header, Resource, kind};
use crate::tree::Image;

const LARGEST_XML: u64 = 64 << 20;
const LARGEST_METADATA: u64 = 1 << 30;
const MOST_SOLID_CHUNKS: usize = 1 << 24;
const PIECE: usize = 1 << 20;

/// Contents of files, which an image holds once however many have them.
#[derive(Clone, Copy, Debug)]
pub struct Blob {
    pub hash: Hash,
    pub len: u64,
    place: Place,
}

#[derive(Clone, Copy, Debug)]
enum Place {
    Own(Resource),
    Solid { resource: usize, offset: u64 },
}

type ChunkId = (usize, usize);
type SolidChunk = Mutex<Option<Arc<Vec<u8>>>>;

/// A file with Windows images.
#[derive(Debug)]
pub struct Wim<S> {
    source: S,
    header: Header,
    index: [u8; 32],
    descriptions: Vec<ImageDescription>,
    metadata: Vec<Entry>,
    blobs: HashMap<Hash, Blob>,
    solids: Vec<Chunks>,
    unpacked: Mutex<HashMap<ChunkId, Weak<SolidChunk>>>,
}

fn is_solid_resource(entry: &Entry) -> bool {
    const MARK: u64 = 1 << 32;
    entry.resource.original == MARK
}

impl<S: ReadAt> Wim<S> {
    pub fn open(source: S) -> Result<Self> {
        let header = Header::read(&source)?;
        let table = read_table(&source, header.blobs)?;
        let entries = parse_entries(&table)?;
        let xml = read_plain(&source, header.xml, LARGEST_XML)?;
        let index = Sha256::new()
            .chain_update(header.raw)
            .chain_update(&table)
            .chain_update(&xml)
            .finalize()
            .into();
        let descriptions = ImageDescription::read_all(&xml)?;
        let mut wim = Self {
            source,
            header,
            index,
            descriptions,
            metadata: Vec::new(),
            blobs: HashMap::with_capacity(entries.len()),
            solids: Vec::new(),
            unpacked: Mutex::default(),
        };
        let mut room = MOST_SOLID_CHUNKS;
        for run in entries
            .chunk_by(|entry, next| entry.resource.is(kind::SOLID) && next.resource.is(kind::SOLID))
        {
            match run {
                [entry] if !entry.resource.is(kind::SOLID) => wim.add_own(*entry),
                run => wim.add_solid(run, &mut room)?,
            }
        }
        if wim.metadata.len() < wim.header.images as usize {
            return Err(Error::Damaged("an image without files"));
        }
        Ok(wim)
    }

    fn add_own(&mut self, entry: Entry) {
        if entry.is_metadata() {
            return self.metadata.push(entry);
        }
        let blob = Blob {
            hash: entry.hash,
            len: entry.resource.original,
            place: Place::Own(entry.resource),
        };
        self.blobs.insert(entry.hash, blob);
    }

    fn add_solid(&mut self, run: &[Entry], room: &mut usize) -> Result<()> {
        let first = self.solids.len();
        let mut starts = Vec::new();
        let mut end = 0;
        for entry in run.iter().filter(|entry| is_solid_resource(entry)) {
            let chunks = Chunks::read_solid(&self.source, entry.resource, *room)?;
            *room -= chunks.count();
            starts.push(end);
            end += chunks.len();
            self.solids.push(chunks);
        }
        for entry in run.iter().filter(|entry| !is_solid_resource(entry)) {
            let Resource { offset, stored, .. } = entry.resource;
            let after = starts.partition_point(|start| *start <= offset);
            let index = after
                .checked_sub(1)
                .ok_or(Error::Damaged("no solid resource"))?;
            let offset = offset - starts[index];
            if offset.saturating_add(stored) > self.solids[first + index].len() {
                return Err(Error::Damaged("contents outside of their resource"));
            }
            let place = Place::Solid {
                resource: first + index,
                offset,
            };
            let blob = Blob {
                hash: entry.hash,
                len: stored,
                place,
            };
            self.blobs.insert(entry.hash, blob);
        }
        Ok(())
    }

    /// The SHA-256 digest of the header, the table of contents and the
    /// descriptions. As the table has the digests of all contents, whatever is
    /// read from a file with a known one is what it was when that was taken.
    pub fn index_digest(&self) -> [u8; 32] {
        self.index
    }

    /// What the images are, in their order.
    pub fn descriptions(&self) -> &[ImageDescription] {
        &self.descriptions
    }

    pub fn blob(&self, hash: &Hash) -> Option<&Blob> {
        self.blobs.get(hash)
    }

    /// The files of the image with an index, the first of which is 1.
    pub fn image(&self, index: u32) -> Result<Image> {
        let missing = Error::NoImage(index);
        let place = index.checked_sub(1).map(|place| place as usize);
        let Some(entry) = place.and_then(|place| self.metadata.get(place)) else {
            return Err(missing);
        };
        let Resource {
            stored, original, ..
        } = entry.resource;
        if stored.max(original) > LARGEST_METADATA {
            return Err(Error::Damaged("length of the list of files"));
        }
        let blob = Blob {
            hash: entry.hash,
            len: original,
            place: Place::Own(entry.resource),
        };
        let mut bytes = Vec::new();
        self.reader().read(&blob, |piece| {
            bytes.extend_from_slice(piece);
            Ok(())
        })?;
        Image::parse(&bytes)
    }

    /// Orders contents as they lie in the file, in groups best read by one
    /// thread each.
    pub fn schedule(&self, blobs: impl IntoIterator<Item = Blob>) -> Vec<Vec<Blob>> {
        let mut groups: BTreeMap<(u64, usize), Vec<Blob>> = BTreeMap::new();
        for blob in blobs {
            let group = match blob.place {
                Place::Own(resource) => (resource.offset, 0),
                Place::Solid { resource, offset } => {
                    let chunks = &self.solids[resource];
                    let chunk = offset / chunks.chunk_size() as u64;
                    (chunks.start(), chunk as usize)
                }
            };
            groups.entry(group).or_default().push(blob);
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        for group in &mut groups {
            group.sort_by_key(|blob| match blob.place {
                Place::Own(resource) => resource.offset,
                Place::Solid { offset, .. } => offset,
            });
        }
        groups
    }

    /// The most memory a [`BlobReader`] takes.
    pub fn reader_size(&self) -> usize {
        let sizes = self.solids.iter().map(Chunks::chunk_size);
        sizes.max().unwrap_or(self.header.chunk_size as usize)
    }

    pub fn reader(&self) -> BlobReader<'_, S> {
        BlobReader {
            wim: self,
            decompressor: Decompressor::default(),
            buffer: Vec::new(),
            solid: None,
        }
    }
}

#[derive(Debug)]
struct Loaded {
    id: ChunkId,
    bytes: Arc<Vec<u8>>,
    _shared: Arc<SolidChunk>,
}

/// Reads contents, one after the other. Each thread has its own.
#[derive(Debug)]
pub struct BlobReader<'a, S> {
    wim: &'a Wim<S>,
    decompressor: Decompressor,
    buffer: Vec<u8>,
    solid: Option<Loaded>,
}

impl<S: ReadAt> BlobReader<'_, S> {
    /// Hands contents piece by piece to `write`, and fails if they are not what
    /// their digest says. By then all of them were written.
    pub fn read(
        &mut self,
        blob: &Blob,
        mut write: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> Result<()> {
        let mut digest = Sha1::new();
        let mut take = |piece: &[u8]| {
            digest.update(piece);
            write(piece).map_err(Error::Write)
        };
        match blob.place {
            Place::Own(resource) if resource.is(kind::COMPRESSED) => {
                self.read_compressed(resource, &mut take)?;
            }
            Place::Own(resource) => self.read_stored(resource, &mut take)?,
            Place::Solid { resource, offset } => {
                self.read_solid(resource, offset, blob.len, &mut take)?;
            }
        }
        if Hash(digest.finalize().into()) != blob.hash {
            return Err(Error::Damaged("contents differ from their digest"));
        }
        Ok(())
    }

    fn read_stored(
        &mut self,
        resource: Resource,
        take: &mut impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut done = 0;
        while done < resource.stored {
            let len = (resource.stored - done).min(PIECE as u64);
            self.buffer.resize(len as usize, 0);
            self.wim
                .source
                .read_exact_at(&mut self.buffer, resource.offset + done)
                .map_err(Error::Read)?;
            take(&self.buffer)?;
            done += len;
        }
        Ok(())
    }

    fn read_compressed(
        &mut self,
        resource: Resource,
        take: &mut impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let Header {
            compression,
            chunk_size,
            ..
        } = self.wim.header;
        let source = &self.wim.source;
        let chunks = Chunks::read(source, resource, compression, chunk_size)?;
        for index in 0..chunks.count() {
            chunks.load(source, index, &mut self.decompressor, &mut self.buffer)?;
            take(&self.buffer)?;
        }
        Ok(())
    }

    fn read_solid(
        &mut self,
        resource: usize,
        offset: u64,
        len: u64,
        take: &mut impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let chunk_size = self.wim.solids[resource].chunk_size() as u64;
        let mut at = offset;
        let end = offset + len;
        while at < end {
            let index = (at / chunk_size) as usize;
            let bytes = self.solid_chunk((resource, index))?;
            let start = (at % chunk_size) as usize;
            let len = (end - at).min((bytes.len() - start) as u64) as usize;
            take(&bytes[start..start + len])?;
            at += len as u64;
        }
        Ok(())
    }

    fn solid_chunk(&mut self, id: ChunkId) -> Result<Arc<Vec<u8>>> {
        if let Some(loaded) = self.solid.as_ref().filter(|loaded| loaded.id == id) {
            return Ok(loaded.bytes.clone());
        }
        self.solid = None;
        let shared: Arc<SolidChunk> = {
            let mut unpacked = self.wim.unpacked.lock();
            unpacked.retain(|_, chunk| chunk.strong_count() > 0);
            match unpacked.get(&id).and_then(Weak::upgrade) {
                Some(chunk) => chunk,
                None => {
                    let chunk = Arc::default();
                    unpacked.insert(id, Arc::downgrade(&chunk));
                    chunk
                }
            }
        };
        let mut chunk = shared.lock();
        let bytes = if let Some(bytes) = &*chunk {
            bytes.clone()
        } else {
            let (resource, index) = id;
            let mut output = Vec::new();
            let source = &self.wim.source;
            let solid = &self.wim.solids[resource];
            solid.load(source, index, &mut self.decompressor, &mut output)?;
            chunk.insert(Arc::new(output)).clone()
        };
        drop(chunk);
        self.solid = Some(Loaded {
            id,
            bytes: bytes.clone(),
            _shared: shared,
        });
        Ok(bytes)
    }
}
