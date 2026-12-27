use std::fmt;
use std::sync::{Mutex, PoisonError};

use rikka_nt_executive::PageMap;
use rikka_nt_ring0_abi::{MEMORY_BASE, PAGE_LEN};

use crate::{Error, Memory, Result};

pub(crate) struct Exchange {
    start: u64,
    pages: Mutex<PageMap<'static>>,
}

impl fmt::Debug for Exchange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Exchange")
            .field("start", &self.start)
            .finish_non_exhaustive()
    }
}

impl Exchange {
    pub(crate) fn new(memory: &mut Memory, len: u64) -> Result<Self> {
        let start = memory.take(len)?;
        let pages = (len / PAGE_LEN) as usize;
        let words = vec![0; PageMap::words_for(pages)].leak();
        Ok(Self {
            start,
            pages: Mutex::new(PageMap::new(words, pages)),
        })
    }

    pub(crate) fn take(&self, len: usize) -> Result<u64> {
        let count = len.div_ceil(PAGE_LEN as usize).max(1);
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let first = pages.take(count, 1).ok_or(Error::MemoryFull)?;
        Ok(MEMORY_BASE + self.start + first as u64 * PAGE_LEN)
    }

    pub(crate) fn give_back(&self, address: u64) {
        let page = (address - MEMORY_BASE - self.start) / PAGE_LEN;
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        if pages.give_back(page as usize).is_none() {
            tracing::error!(address, "memory given back that was not taken");
        }
    }
}
