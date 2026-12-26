use rikka_nt_kernel::subsystem::process_id;

use crate::layout::handle_entry;
use crate::session::{HANDLE_LIMIT, Session};
use crate::worlds::Worlds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum HandleKind {
    Window = 1,
    Menu = 2,
    Cursor = 3,
    Hook = 5,
    Procedure = 7,
    Accelerators = 8,
    Monitor = 12,
    InputContext = 17,
}

#[derive(Debug)]
pub(crate) struct Handles {
    uniques: Vec<u16>,
    kinds: Vec<Option<HandleKind>>,
    makers: Vec<u32>,
    free: Vec<usize>,
}

const FIRST: usize = 0x10;

impl Handles {
    pub(crate) fn new() -> Self {
        Self {
            uniques: vec![1; FIRST],
            kinds: vec![None; FIRST],
            makers: vec![0; FIRST],
            free: Vec::new(),
        }
    }

    pub(crate) fn insert(
        &mut self,
        shared: &Worlds,
        kind: HandleKind,
        offset: u64,
        thread: u32,
        desktop: u64,
    ) -> Option<u32> {
        let index = self.free.pop().unwrap_or_else(|| {
            self.uniques.push(1);
            self.kinds.push(None);
            self.makers.push(0);
            self.uniques.len() - 1
        });
        if index >= HANDLE_LIMIT {
            return None;
        }
        let unique = self.uniques[index];
        self.kinds[index] = Some(kind);
        self.makers[index] = process_id();
        let at = Session::handle_entry(index);
        shared.put(at + handle_entry::OBJECT, offset);
        shared.put(at + handle_entry::OWNER, u64::from(thread));
        shared.put(at + handle_entry::DESKTOP, desktop);
        shared.put(at + handle_entry::UNIQUE, unique);
        shared.put(at + handle_entry::FLAGS, 0u8);
        shared.put(at + handle_entry::KIND, kind as u8);
        Some(u32::from(unique) << 16 | index as u32)
    }

    pub(crate) fn remove(&mut self, shared: &Worlds, handle: u32) {
        let index = (handle & 0xffff) as usize;
        if self.kind(handle).is_none() {
            return;
        }
        self.kinds[index] = None;
        self.uniques[index] = (self.uniques[index] % 0x7ffe) + 1;
        shared.clear(Session::handle_entry(index), handle_entry::LEN);
        self.free.push(index);
    }

    pub(crate) fn of_process(&self, process: u32, kind: HandleKind) -> Vec<u32> {
        let handles = self.all_of_process(process).into_iter();
        handles
            .filter(|handle| self.kind(*handle) == Some(kind))
            .collect()
    }

    pub(crate) fn all_of_process(&self, process: u32) -> Vec<u32> {
        let entries = self.makers.iter().zip(&self.kinds).zip(&self.uniques);
        entries
            .enumerate()
            .filter(|(_, ((maker, kind), _))| **maker == process && kind.is_some())
            .map(|(index, (_, unique))| u32::from(*unique) << 16 | index as u32)
            .collect()
    }

    pub(crate) fn kind(&self, handle: u32) -> Option<HandleKind> {
        let index = (handle & 0xffff) as usize;
        let unique = (handle >> 16) as u16;
        let kind = self.kinds.get(index).copied().flatten()?;
        (unique == 0 || unique == self.uniques[index]).then_some(kind)
    }
}
