use rikka_nt_win32k::{Picture, Point};

pub(crate) const FORMAT: &str = "DragImageBits";

const HEADER_LEN: usize = 24;
const LONGEST_SIDE: i32 = 1024;

pub(crate) fn read(bytes: &[u8]) -> Option<Picture> {
    let word = |at: usize| {
        let word = bytes.get(at..at + 4)?.first_chunk()?;
        Some(i32::from_le_bytes(*word))
    };
    let [width, height, x, y] = [word(0)?, word(4)?, word(8)?, word(12)?];
    let is_sane = |side: i32| (1..=LONGEST_SIDE).contains(&side);
    if !is_sane(width) || !is_sane(height) {
        return None;
    }
    let len = (width * height) as usize * 4;
    let pixels = bytes.get(HEADER_LEN..HEADER_LEN + len)?;
    let rows = pixels.chunks_exact(width as usize * 4).rev();
    let pixels = rows
        .flat_map(|row| row.as_chunks().0)
        .map(|pixel| u32::from_le_bytes(*pixel))
        .collect();
    Some(Picture {
        width,
        height,
        grip: Point { x, y },
        pixels,
    })
}
