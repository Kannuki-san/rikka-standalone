use crate::raw::{raw, read_all};

raw! {
    Slice {
        offset: u32,
        len: u32,
        chopped: u16,
    }
    Tile {
        offset: u32,
        len: u32,
        row: u16,
        column: u16,
        reserved: u16,
        anchor: u8,
        more_reserved: u8,
    }
}

/// How a program says where slices lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slicing {
    /// Structures of this many bytes, of which only the front matters.
    Slices(usize),
    /// The tiles of AV1.
    Tiles,
}

impl Slicing {
    /// The long structures of H.264.
    pub const LONG: Self = Self::Slices(864);
    /// The structures that only say where a slice lies.
    pub const SHORT: Self = Self::Slices(size_of::<Slice>());
}

/// Coded slices or tiles, one after the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bitstream {
    pub data: Vec<u8>,
    /// Where each piece begins and how long it is.
    pub pieces: Vec<(u32, u32)>,
}

impl Bitstream {
    /// Adds the pieces a program tells of in `slices`, which lie in `data`.
    /// Pieces that lie outside are left out.
    pub fn add(&mut self, slicing: Slicing, slices: &[u8], data: &[u8]) {
        match slicing {
            Slicing::Slices(stride) => {
                for one in slices.chunks_exact(stride.max(size_of::<Slice>())) {
                    if let Some(slice) = crate::raw::read::<Slice>(one, size_of::<Slice>()) {
                        const WITHOUT_START: [u16; 2] = [2, 3];
                        let goes_on = WITHOUT_START.contains(&{ slice.chopped });
                        self.push(data, slice.offset, slice.len, goes_on);
                    }
                }
            }
            Slicing::Tiles => {
                let mut tiles: Vec<Tile> = read_all(slices);
                tiles.sort_by_key(|tile| (tile.row, tile.column));
                for tile in tiles {
                    self.push(data, tile.offset, tile.len, false);
                }
            }
        }
    }

    fn push(&mut self, data: &[u8], offset: u32, len: u32, goes_on: bool) {
        let start = offset as usize;
        let Some(bytes) = start
            .checked_add(len as usize)
            .and_then(|end| data.get(start..end))
        else {
            return;
        };
        let at = self.data.len() as u32;
        self.data.extend_from_slice(bytes);
        match self.pieces.last_mut() {
            Some((_, whole)) if goes_on => *whole += len,
            _ => self.pieces.push((at, len)),
        }
    }

    pub(crate) fn first_unit(&self) -> Option<&[u8]> {
        const MARK: [u8; 3] = [0, 0, 1];
        let (start, len) = *self.pieces.first()?;
        let piece = self.data.get(start as usize..(start + len) as usize)?;
        let mark = piece.windows(MARK.len()).position(|bytes| bytes == MARK);
        Some(mark.map_or(piece, |at| &piece[at + MARK.len()..]))
    }
}
