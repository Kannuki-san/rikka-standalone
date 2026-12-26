use rikka_nt_kernel::subsystem::{ObjectRef, SectionPart};

use super::surface::{Format, Surface};
use super::table::Gdi;

const WORDS: usize = 6;

fn words_of(handle: u32, surface: &Surface, sections: &mut Vec<ObjectRef>) -> Option<[u32; WORDS]> {
    let part = surface
        .section()
        .filter(|_| surface.format == Format::Rgb32)?;
    let section = part.section();
    let known = sections.iter().position(|known| known.is(&section));
    let index = known.unwrap_or_else(|| {
        sections.push(section);
        sections.len() - 1
    });
    Some([
        handle,
        index as u32,
        part.offset() as u32,
        surface.width as u32,
        surface.height as u32,
        surface.is_bottom_up.into(),
    ])
}

pub(crate) fn save(gdi: &Gdi, sections: &mut Vec<ObjectRef>) -> Vec<u8> {
    let bitmaps = gdi.shared_bitmaps();
    let words = bitmaps
        .iter()
        .map(|(handle, bitmap)| words_of(*handle, &bitmap.surface.lock(), sections));
    let words: Option<Vec<_>> = words.collect();
    let words = words.unwrap_or_default().into_iter().flatten();
    words.flat_map(u32::to_le_bytes).collect()
}

pub(crate) fn restore(gdi: &Gdi, sections: &[ObjectRef], saved: &[u8]) -> bool {
    if saved.is_empty() || !gdi.shared_bitmaps().is_empty() {
        return false;
    }
    let words = saved
        .as_chunks()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word));
    let words: Vec<u32> = words.collect();
    words.as_chunks::<WORDS>().0.iter().all(|bitmap| {
        let [handle, section, offset, width, height, is_bottom_up] = *bitmap;
        let (width, height) = (width as i32, height as i32);
        let len = Surface::len_for(width, height, &Format::Rgb32);
        let section = sections.get(section as usize);
        let part = section.and_then(|section| SectionPart::of(section, offset as usize, len).ok());
        part.is_some_and(|part| {
            let is_bottom_up = is_bottom_up != 0;
            let surface = Surface::in_section(part, width, height, Format::Rgb32, is_bottom_up);
            gdi.shared_bitmap(surface) == handle
        })
    })
}
