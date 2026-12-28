use std::io;

use zstd::bulk::{Compressor, Decompressor};

const DICTIONARY: [u8; 4] = [0x37, 0xa4, 0x30, 0xec];
const LONGEST_PART: usize = 64 << 20;

/// One part of what a driver tells of a compiled shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryPart {
    pub key: Vec<u8>,
    pub data: Vec<u8>,
}

/// A shader needs a dictionary but is not compressed in the known way.
#[derive(Debug, thiserror::Error)]
#[error("failed to free a shader of its dictionary: {0}")]
pub struct DictionaryError(#[from] io::Error);

/// Makes the parts of a shader readable without the dictionary among them, which goes.
///
/// NVIDIA's driver trains a compression dictionary in each process and hands it out as a part of
/// every shader it compressed with it, but refuses those shaders in all other processes.
pub fn without_dictionary(parts: Vec<BinaryPart>) -> Result<Vec<BinaryPart>, DictionaryError> {
    let (dictionaries, mut parts): (Vec<_>, Vec<_>) = parts
        .into_iter()
        .partition(|part| part.data.starts_with(&DICTIONARY));
    if let Some(dictionary) = dictionaries.first() {
        let mut decompressor = Decompressor::with_dictionary(&dictionary.data)?;
        let mut compressor = Compressor::new(zstd::DEFAULT_COMPRESSION_LEVEL)?;
        for part in &mut parts {
            part.data = recompressed(&part.data, &mut decompressor, &mut compressor)?;
        }
    }
    Ok(parts)
}

fn recompressed(
    data: &[u8],
    decompressor: &mut Decompressor<'_>,
    compressor: &mut Compressor<'_>,
) -> io::Result<Vec<u8>> {
    let malformed = || io::Error::from(io::ErrorKind::InvalidData);
    let (told_len, frame) = data.split_first_chunk().ok_or_else(malformed)?;
    let len = u32::from_le_bytes(*told_len) as usize;
    if len > LONGEST_PART {
        return Err(malformed());
    }
    let plain = decompressor.decompress(frame, len)?;
    if plain.len() != len {
        return Err(malformed());
    }
    Ok([told_len.as_slice(), &compressor.compress(&plain)?].concat())
}
