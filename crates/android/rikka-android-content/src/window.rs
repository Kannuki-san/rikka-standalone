use std::io::{self, Read as _, Seek as _, Write as _};

use rikka_android_binder::{Error, Reader, Result, Writer};
use rustix::fs::MemfdFlags;

use crate::table::Cell;

const NAME: &str = "rikka";
/// How long a window is at most.
const LONGEST: usize = 2 << 20;
/// How long a window may be that lies in the parcel itself.
const INLINE: usize = 16 << 10;
const SLOT: usize = 16;

const NULL: i32 = 0;
const WHOLE: i32 = 1;
const REAL: i32 = 2;
const TEXT: i32 = 3;
const BYTES: i32 = 4;

/// Writes as many rows from `start` on as a window takes. The contents of
/// texts lie at its beginning, and what stands in the cells at its end, the
/// first cell last.
pub(crate) fn write(parcel: &mut Writer, rows: &[Vec<Cell>], columns: usize, start: usize) {
    let mut heap = Vec::new();
    let mut slots: Vec<[u8; SLOT]> = Vec::new();
    let mut count = 0;
    for row in rows.iter().skip(start) {
        let added: usize = row.iter().map(len_of).sum();
        let len = heap.len() + added + (slots.len() + columns) * SLOT;
        if len > LONGEST && count > 0 {
            break;
        }
        slots.extend(row.iter().map(|cell| slot(cell, &mut heap)));
        count += 1;
    }
    heap.resize(heap.len().next_multiple_of(4), 0);
    heap.extend(slots.iter().rev().flatten());
    parcel.i32(start as i32);
    parcel.string8(Some(NAME));
    parcel.i32(count);
    parcel.i32(columns as i32);
    parcel.i32(heap.len() as i32);
    let shared = (heap.len() > INLINE).then(|| share(&heap));
    match shared {
        Some(Ok(file)) => {
            parcel.bool(true);
            parcel.file(file);
        }
        Some(Err(error)) => {
            tracing::error!(%error, "failed to share a table");
            parcel.bool(false);
        }
        None => {
            parcel.bool(false);
            parcel.raw(&heap);
        }
    }
}

fn share(contents: &[u8]) -> io::Result<std::fs::File> {
    let file = rustix::fs::memfd_create(NAME, MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(file);
    file.write_all(contents)?;
    Ok(file)
}

fn len_of(cell: &Cell) -> usize {
    match cell {
        Cell::Text(text) => text.len() + 1,
        Cell::Bytes(bytes) => bytes.len(),
        Cell::Null | Cell::Whole(_) | Cell::Real(_) => 0,
    }
}

fn slot(cell: &Cell, heap: &mut Vec<u8>) -> [u8; SLOT] {
    let mut keep = |bytes: &[u8], end: &[u8]| {
        let at = heap.len() as u64;
        heap.extend(bytes);
        heap.extend(end);
        let len = (bytes.len() + end.len()) as u64;
        (at | len << 32).to_le_bytes()
    };
    let (kind, value) = match cell {
        Cell::Null => (NULL, [0; 8]),
        Cell::Whole(number) => (WHOLE, number.to_le_bytes()),
        Cell::Real(number) => (REAL, number.to_le_bytes()),
        Cell::Text(text) => (TEXT, keep(text.as_bytes(), &[0])),
        Cell::Bytes(bytes) => (BYTES, keep(bytes, &[])),
    };
    let mut slot = [0; SLOT];
    slot[..4].copy_from_slice(&kind.to_le_bytes());
    slot[4..12].copy_from_slice(&value);
    slot
}

/// Reads the rows of a window.
pub(crate) fn read(parcel: &mut Reader) -> Result<Vec<Vec<Cell>>> {
    let _start = parcel.i32()?;
    let _name = parcel.string8()?;
    let [rows, columns, len] =
        [parcel.u32()?, parcel.u32()?, parcel.u32()?].map(|len| len as usize);
    let contents = match parcel.bool()? {
        true => {
            let mut file = std::fs::File::from(parcel.file()?);
            let mut contents = Vec::new();
            file.rewind()?;
            file.take(len as u64).read_to_end(&mut contents)?;
            contents
        }
        false => parcel.raw(len)?.to_vec(),
    };
    let cell = |index: usize| {
        let end = len.checked_sub(index * SLOT).ok_or(Error::Parcel)?;
        let start = end.checked_sub(SLOT).ok_or(Error::Parcel)?;
        let slot = contents.get(start..end).ok_or(Error::Parcel)?;
        read_cell(slot, &contents)
    };
    (0..rows)
        .map(|row| {
            (0..columns)
                .map(|column| cell(row * columns + column))
                .collect()
        })
        .collect()
}

fn read_cell(slot: &[u8], contents: &[u8]) -> Result<Cell> {
    let number = |range: std::ops::Range<usize>| {
        let mut bytes = [0; 8];
        bytes[..range.len()].copy_from_slice(&slot[range]);
        u64::from_le_bytes(bytes)
    };
    let kept = || {
        let (at, len) = (number(4..8) as usize, number(8..12) as usize);
        contents.get(at..at + len).ok_or(Error::Parcel)
    };
    Ok(match number(0..4) as i32 {
        NULL => Cell::Null,
        WHOLE => Cell::Whole(number(4..12) as i64),
        REAL => Cell::Real(f64::from_bits(number(4..12))),
        TEXT => {
            let bytes = kept()?;
            let text = bytes.strip_suffix(&[0]).unwrap_or(bytes);
            Cell::Text(String::from_utf8_lossy(text).into_owned())
        }
        BYTES => Cell::Bytes(kept()?.to_vec()),
        _ => return Err(Error::Parcel),
    })
}
