use std::collections::HashMap;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;

const FIRST: u16 = 0xc000;

#[derive(Clone, Debug)]
pub(crate) struct Atom {
    pub(crate) name: String,
    pub(crate) references: u32,
}

#[derive(Debug, Default)]
struct Table {
    by_number: Vec<Option<Atom>>,
    by_name: HashMap<String, u16>,
}

#[derive(Debug, Default)]
pub(crate) struct Atoms(Mutex<Table>);

fn folded(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

fn slot_of(atom: u16) -> Option<usize> {
    atom.checked_sub(FIRST).map(usize::from)
}

impl Atoms {
    pub(crate) fn add(&self, name: &str) -> Result<u16, NtStatus> {
        let mut table = self.0.lock();
        let key = folded(name);
        if let Some(&atom) = table.by_name.get(&key) {
            let known = slot_of(atom).and_then(|slot| table.by_number.get_mut(slot));
            if let Some(Some(known)) = known {
                known.references += 1;
            }
            return Ok(atom);
        }
        let free = table.by_number.iter().position(Option::is_none);
        let slot = free.unwrap_or(table.by_number.len());
        let atom = u16::try_from(slot)
            .ok()
            .and_then(|slot| FIRST.checked_add(slot))
            .ok_or(NtStatus::INSUFFICIENT_RESOURCES)?;
        if slot == table.by_number.len() {
            table.by_number.push(None);
        }
        table.by_number[slot] = Some(Atom {
            name: name.to_owned(),
            references: 1,
        });
        table.by_name.insert(key, atom);
        Ok(atom)
    }

    pub(crate) fn find(&self, name: &str) -> Option<u16> {
        self.0.lock().by_name.get(&folded(name)).copied()
    }

    pub(crate) fn get(&self, atom: u16) -> Option<Atom> {
        self.0.lock().by_number.get(slot_of(atom)?)?.clone()
    }

    pub(crate) fn release(&self, atom: u16) -> Result<(), NtStatus> {
        let Some(slot) = slot_of(atom) else {
            return Ok(());
        };
        let mut table = self.0.lock();
        let Some(Some(known)) = table.by_number.get_mut(slot) else {
            return Err(NtStatus::INVALID_HANDLE);
        };
        known.references -= 1;
        if known.references == 0 {
            let key = folded(&known.name);
            table.by_number[slot] = None;
            table.by_name.remove(&key);
        }
        Ok(())
    }
}

pub(crate) fn is_number(atom: u16) -> bool {
    atom < FIRST
}
