use core::ptr;
use core::slice;
use core::sync::atomic::{AtomicPtr, AtomicU8, AtomicU16, Ordering};

use rikka_nt_executive::{Capitals, CodePage, Tag};

use crate::memory;

const TAG: Tag = Tag(u32::from_le_bytes(*b"Nls "));

struct Tables {
    ansi: CodePage<'static>,
    oem: CodePage<'static>,
    capitals: Capitals<'static>,
}

static TABLES: AtomicPtr<Tables> = AtomicPtr::new(ptr::null_mut());

pub(crate) struct Facts {
    pub(crate) number: AtomicU16,
    pub(crate) has_pairs: AtomicU8,
    pub(crate) leads: AtomicPtr<u16>,
}

impl Facts {
    const fn new() -> Self {
        Self {
            number: AtomicU16::new(CodePage::UTF8.number()),
            has_pairs: AtomicU8::new(0),
            leads: AtomicPtr::new(ptr::null_mut()),
        }
    }

    fn tell(&self, page: &CodePage<'static>) {
        self.number.store(page.number(), Ordering::Relaxed);
        if let Some(leads) = page.leads() {
            self.leads
                .store(leads.as_ptr().cast_mut(), Ordering::Relaxed);
            self.has_pairs.store(1, Ordering::Relaxed);
        }
    }
}

pub(crate) static ANSI: Facts = Facts::new();
pub(crate) static OEM: Facts = Facts::new();

fn tables() -> Option<&'static Tables> {
    unsafe { TABLES.load(Ordering::Acquire).as_ref() }
}

pub(crate) fn ansi() -> CodePage<'static> {
    tables().map_or(CodePage::UTF8, |tables| tables.ansi)
}

pub(crate) fn oem() -> CodePage<'static> {
    tables().map_or(CodePage::UTF8, |tables| tables.oem)
}

fn without_table(letter: u16, change: impl Fn(&u8) -> u8) -> u16 {
    u8::try_from(letter).map_or(letter, |letter| change(&letter).into())
}

pub(crate) fn upper(letter: u16) -> u16 {
    match tables() {
        Some(tables) => tables.capitals.upper(letter),
        None => without_table(letter, u8::to_ascii_uppercase),
    }
}

pub(crate) fn lower(letter: u16) -> u16 {
    match tables() {
        Some(tables) => tables.capitals.lower(letter),
        None => without_table(letter, u8::to_ascii_lowercase),
    }
}

pub(crate) unsafe fn place(files: *const [[u64; 2]; 3]) -> Option<()> {
    let words = |[address, len]: [u64; 2]| -> &'static [u16] {
        unsafe { slice::from_raw_parts(address as *const u16, len as usize / 2) }
    };
    let [ansi, oem, capitals] = unsafe { files.read() }.map(words);
    let tables = Tables {
        ansi: CodePage::of(ansi)?,
        oem: CodePage::of(oem)?,
        capitals: Capitals::of(capitals)?,
    };
    ANSI.tell(&tables.ansi);
    OEM.tell(&tables.oem);
    let place = memory::take(size_of::<Tables>(), TAG)?.cast::<Tables>();
    unsafe { place.write(tables) };
    TABLES.store(place.as_ptr(), Ordering::Release);
    Some(())
}
