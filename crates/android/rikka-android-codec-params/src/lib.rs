//! The parameters of Codec 2.0 as they travel: one after another in a blob.

const HEADER_LEN: usize = 8;
const ALIGNMENT: usize = 8;

/// A parameter of Codec 2.0: which it is, and the words it consists of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub index: u32,
    pub words: Vec<u32>,
}

impl Param {
    #[must_use]
    pub fn new(index: u32, words: impl Into<Vec<u32>>) -> Self {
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
#[must_use]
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
