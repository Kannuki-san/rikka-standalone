use rikka_encoding::from_utf16_bytes_lossy;

use crate::read::{u16_at, u32_at};

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip(&mut self, len: usize) -> Option<()> {
        self.at += len;
        (self.at <= self.bytes.len()).then_some(())
    }

    fn align(&mut self) {
        self.at = self.at.next_multiple_of(4);
    }

    fn short(&mut self) -> Option<u16> {
        let short = u16_at(self.bytes, self.at).ok()?;
        self.at += size_of::<u16>();
        Some(short)
    }

    fn long(&mut self) -> Option<u32> {
        let long = u32_at(self.bytes, self.at).ok()?;
        self.at += size_of::<u32>();
        Some(long)
    }

    fn text(&mut self) -> Option<String> {
        let mut units = Vec::new();
        loop {
            match self.short()? {
                0 => return Some(String::from_utf16_lossy(&units)),
                unit => units.push(unit),
            }
        }
    }

    fn text_or_number(&mut self) -> Option<String> {
        const IS_NUMBER: u16 = 0xffff;
        let start = self.at;
        if self.short()? == IS_NUMBER {
            self.short()?;
            return Some(String::new());
        }
        self.at = start;
        self.text()
    }
}

type Template = fn(&mut Reader<'_>, &mut Vec<String>) -> Option<()>;

fn read(template: Template, bytes: &[u8]) -> Vec<String> {
    let mut texts = Vec::new();
    let _ = template(&mut Reader { bytes, at: 0 }, &mut texts);
    texts
}

pub(crate) fn texts_of_menu(bytes: &[u8]) -> Vec<String> {
    read(menu, bytes)
}

pub(crate) fn texts_of_dialog(bytes: &[u8]) -> Vec<String> {
    read(dialog, bytes)
}

pub(crate) fn texts_of_table(bytes: &[u8]) -> Vec<String> {
    counted_texts(bytes).map(from_utf16_bytes_lossy).collect()
}

pub(crate) fn counted_texts(mut rest: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let (len, after) = rest.split_first_chunk()?;
        let len = usize::from(u16::from_le_bytes(*len)) * size_of::<u16>();
        let text;
        (text, rest) = after.split_at_checked(len)?;
        Some(text)
    })
}

fn menu(reader: &mut Reader<'_>, texts: &mut Vec<String>) -> Option<()> {
    const EXTENDED: u16 = 1;
    const OPENS_MENU: u16 = 0x10;
    const HAS_HELP: u16 = 1;
    let is_extended = reader.short()? == EXTENDED;
    let head_len = reader.short()?;
    reader.skip(head_len.into())?;
    loop {
        if is_extended {
            reader.align();
            reader.skip(12)?;
            let has_help = reader.short()? & HAS_HELP != 0;
            texts.push(reader.text()?);
            if has_help {
                reader.align();
                reader.skip(4)?;
            }
        } else {
            if reader.short()? & OPENS_MENU == 0 {
                reader.skip(2)?;
            }
            texts.push(reader.text()?);
        }
    }
}

fn dialog(reader: &mut Reader<'_>, texts: &mut Vec<String>) -> Option<()> {
    const EXTENDED: u32 = 0xffff_0001;
    const HAS_FONT: u32 = 0x40;
    const PLACE_LEN: usize = 8;
    let first = reader.long()?;
    let is_extended = first == EXTENDED;
    let style = if is_extended {
        reader.skip(8)?;
        reader.long()?
    } else {
        reader.skip(4)?;
        first
    };
    let count = reader.short()?;
    reader.skip(PLACE_LEN)?;
    let _menu = reader.text_or_number()?;
    let _class = reader.text_or_number()?;
    texts.push(reader.text()?);
    if style & HAS_FONT != 0 {
        reader.skip(if is_extended { 6 } else { 2 })?;
        let _face = reader.text()?;
    }
    for _ in 0..count {
        reader.align();
        reader.skip(if is_extended { 24 } else { 18 })?;
        let _class = reader.text_or_number()?;
        texts.push(reader.text_or_number()?);
        let more_len = reader.short()?;
        reader.skip(more_len.into())?;
    }
    Some(())
}
