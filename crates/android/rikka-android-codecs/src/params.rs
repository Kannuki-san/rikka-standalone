const HEADER_LEN: usize = 8;
const ALIGNMENT: usize = 8;

const INFO: u32 = 0xc000_0000;
const TUNING: u32 = 0x4000_0000;
const FOR_ALL: u32 = 0x2000_0000;
const OF_OUTPUT: u32 = 0x1000_0000;
const OF_STREAM: u32 = 0x0200_0000;
const IS_LIST: u32 = 0x0001_0000;

pub(crate) const RECTANGLE: u32 = INFO | FOR_ALL | 1;
pub(crate) const PICTURE_SIZE: u32 = INFO | OF_OUTPUT | OF_STREAM | 0x1800;
pub(crate) const COLOR: u32 = INFO | OF_OUTPUT | OF_STREAM | 0x1809;
pub(crate) const CODED_COLOR: u32 = INFO | OF_STREAM | 0x1809;
pub(crate) const DEFAULT_COLOR: u32 = TUNING | OF_OUTPUT | OF_STREAM | 0x180b;
pub(crate) const DELAY: u32 = TUNING | OF_OUTPUT | 0x80e;
pub(crate) const BLOCK_POOLS: u32 = TUNING | OF_OUTPUT | IS_LIST | 0x81a;

/// A parameter of Codec 2.0: which it is, and the words it consists of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub index: u32,
    pub words: Vec<u32>,
}

impl Param {
    pub(crate) fn new(index: u32, words: impl Into<Vec<u32>>) -> Self {
        Self {
            index,
            words: words.into(),
        }
    }

    /// Writes parameters one after another, as they travel.
    #[must_use]
    pub fn blob<'a>(all: impl IntoIterator<Item = &'a Self>) -> Vec<u8> {
        let mut blob = Vec::new();
        for param in all {
            let len = HEADER_LEN + size_of_val(param.words.as_slice());
            let words = [len as u32, param.index];
            let words = words.iter().chain(&param.words);
            blob.extend(words.flat_map(|word| word.to_le_bytes()));
            blob.resize(blob.len().next_multiple_of(ALIGNMENT), 0);
        }
        blob
    }
}

/// Reads parameters that lie one after another, up to the first broken one.
pub fn params(mut blob: &[u8]) -> Vec<Param> {
    let mut found = Vec::new();
    while let Some((header, _)) = blob.split_first_chunk::<HEADER_LEN>() {
        let [len, index] = [0, 4].map(|at| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        });
        let Some(body) = blob.get(HEADER_LEN..len as usize) else {
            break;
        };
        let words = body.as_chunks::<4>().0.iter();
        found.push(Param::new(
            index,
            words
                .map(|word| u32::from_le_bytes(*word))
                .collect::<Vec<_>>(),
        ));
        let next = (len as usize).next_multiple_of(ALIGNMENT);
        blob = blob.get(next..).unwrap_or_default();
    }
    found
}
