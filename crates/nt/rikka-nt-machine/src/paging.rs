use rikka_nt_ring0_abi::page_entry::{FRAME, INDEX_BITS, LARGE, PRESENT, ROOT_LEVEL, WRITABLE};
use rikka_nt_ring0_abi::{PAGE_LEN, PageRights, page_span};

use crate::{Memory, Result};

const LARGE_LEVEL: u32 = 1;

#[derive(Debug)]
pub(crate) struct Tables {
    root: u64,
}

impl Tables {
    pub(crate) fn new(memory: &mut Memory) -> Result<Self> {
        let root = memory.take(PAGE_LEN)?;
        Ok(Self { root })
    }

    pub(crate) fn root(&self) -> u64 {
        self.root
    }

    pub(crate) fn map(
        &self,
        memory: &mut Memory,
        address: u64,
        physical: u64,
        len: u64,
        rights: PageRights,
    ) -> Result<()> {
        let mut done = 0;
        while done < len {
            let (to, from) = (address + done, physical + done);
            let large = page_span(LARGE_LEVEL);
            let is_large = (to | from).is_multiple_of(large) && len - done >= large;
            let level = if is_large { LARGE_LEVEL } else { 0 };
            let entry = self.entry(memory, to, level)?;
            let size = if is_large { LARGE } else { 0 };
            memory.write_word(entry, from | rights.bits() | size)?;
            done += page_span(level);
        }
        Ok(())
    }

    pub(crate) fn find(&self, memory: &Memory, address: u64) -> Result<Option<(u64, u64)>> {
        let mut table = self.root;
        for level in (0..=ROOT_LEVEL).rev() {
            let span = page_span(level);
            let index = address / span % (1 << INDEX_BITS);
            let entry = memory.read_word(table + index * 8)?;
            if entry & PRESENT == 0 {
                return Ok(None);
            }
            if level == 0 || entry & LARGE != 0 {
                let within = address % span;
                let base = entry & FRAME & !(span - 1);
                return Ok(Some((base + within, span - within)));
            }
            table = entry & FRAME;
        }
        Ok(None)
    }

    fn entry(&self, memory: &mut Memory, address: u64, level: u32) -> Result<u64> {
        let mut table = self.root;
        let mut at = ROOT_LEVEL;
        loop {
            let index = address / page_span(at) % (1 << INDEX_BITS);
            let entry = table + index * 8;
            if at == level {
                return Ok(entry);
            }
            let known = memory.read_word(entry)?;
            table = if known & PRESENT == 0 {
                let made = memory.take(PAGE_LEN)?;
                memory.write_word(entry, made | PRESENT | WRITABLE)?;
                made
            } else {
                known & FRAME
            };
            at -= 1;
        }
    }
}
