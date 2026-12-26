use rikka_nt_com::{Foreign, Guid, HResult, Outcome, Scratch, encoded, task_memory};
use rikka_nt_kernel::subsystem::{User, Width, call_function, library_import};

use crate::kinds::Kind;
use crate::library::NAME;
use crate::media::Held;

const ALLOCATE: &str = "CoTaskMemAlloc";
const FREE: &str = "CoTaskMemFree";
const CREATE: &str = "CoCreateInstance";
const FULL_PATH: &str = "GetFullPathNameW";
pub(crate) const COM: (&str, &[&str]) = ("combase.dll", &[ALLOCATE, FREE, CREATE]);
pub(crate) const FILES: (&str, &[&str]) = ("kernel32.dll", &[FULL_PATH]);

fn import(function: &str) -> Outcome<u64> {
    library_import(NAME, function).ok_or(HResult::FAILED)
}

pub(super) fn create(class: &Guid, id: &Guid) -> Outcome<Held> {
    const IN_PROCESS: u64 = 1;
    let create = import(CREATE)?;
    let [first, second] = [Scratch::new()?, Scratch::new()?];
    let (class, id) = (first.put(&class.0)?, second.put(&id.0)?);
    Held::made(|to| {
        let arguments = [class, 0, IN_PROCESS, id, to];
        Ok(HResult(call_function(create, &arguments)? as u32))
    })
}

pub(super) fn full_path(name: u64) -> Outcome<String> {
    const UNITS: u64 = (Scratch::LEN / 2) as u64;
    let scratch = Scratch::new()?;
    let to = scratch.put(&[0; 2])?;
    let len = call_function(import(FULL_PATH)?, &[name, UNITS, to, 0])? & 0xffff_ffff;
    if len == 0 || len >= UNITS {
        return Err(HResult::NOT_FOUND);
    }
    Ok(rikka_nt_com::text_at(to)?)
}

pub(super) fn give_text(text: &str, to: User<u64>) -> Outcome {
    let at = task_memory(import(ALLOCATE)?, &encoded(text))?;
    Width::of_process().write(to.address(), at)?;
    Ok(HResult::OK)
}

pub(super) fn give_object(address: u64, to: User<u64>) -> Outcome {
    if address != 0 {
        Foreign::new(address)?;
    }
    Width::of_process().write(to.address(), address)?;
    Ok(HResult::OK)
}

struct Layout {
    pointers_at: usize,
    len: usize,
}

fn layout() -> Layout {
    match Width::of_process() {
        Width::Wide => Layout {
            pointers_at: 64,
            len: 88,
        },
        Width::Narrow => Layout {
            pointers_at: 60,
            len: 72,
        },
    }
}

impl Kind {
    pub(super) fn read(at: u64) -> Outcome<Self> {
        const FORMAT_AT: usize = 44;
        const LONGEST: u32 = 1 << 16;
        let width = Width::of_process();
        let pointers = at + layout().pointers_at as u64;
        let from = User::<u8>::new(at);
        let [major, subtype]: [Guid; 2] =
            [from.cast().read()?, from.byte_offset(16).cast().read()?];
        let [_, is_compressed, sample_len]: [u32; 3] = from.byte_offset(32).cast().read()?;
        let len = User::<u32>::new(width.slot(pointers, 1)).read()?;
        let block = width.read(width.slot(pointers, 2))?;
        if len > LONGEST {
            return Err(HResult::INVALID_ARGUMENT);
        }
        Ok(Self {
            major,
            subtype,
            is_compressed: is_compressed != 0,
            sample_len,
            format: from.byte_offset(FORMAT_AT).cast().read()?,
            block: if block == 0 {
                Vec::new()
            } else {
                User::new(block).read_all(len as usize)?
            },
        })
    }

    fn bytes(&self, block: u64) -> Vec<u8> {
        let width = Width::of_process();
        let mut bytes = [self.major.0, self.subtype.0].concat();
        for number in [
            u32::from(self.sample_len != 0),
            self.is_compressed.into(),
            self.sample_len,
        ] {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend(self.format.0);
        bytes.resize(layout().pointers_at, 0);
        for pointer in [0, self.block.len() as u64, block] {
            width.append(&mut bytes, pointer);
        }
        bytes
    }

    pub(super) fn write(&self, to: u64) -> Outcome {
        let block = if self.block.is_empty() {
            0
        } else {
            task_memory(import(ALLOCATE)?, &self.block)?
        };
        User::new(to).write_all(&self.bytes(block))?;
        Ok(HResult::OK)
    }

    pub(super) fn allocated(&self) -> Outcome<u64> {
        let at = task_memory(import(ALLOCATE)?, &vec![0; layout().len])?;
        self.write(at)?;
        Ok(at)
    }

    pub(super) fn take(at: u64) -> Outcome<Self> {
        let free = import(FREE)?;
        let kind = Self::read(at);
        let width = Width::of_process();
        let block = width.read(width.slot(at + layout().pointers_at as u64, 2))?;
        for memory in [block, at] {
            if memory != 0 {
                call_function(free, &[memory])?;
            }
        }
        kind
    }

    pub(super) fn lent(&self) -> Outcome<(Scratch, u64)> {
        let scratch = Scratch::new()?;
        let len = layout().len;
        if len + self.block.len() > Scratch::LEN {
            return Err(HResult::OUT_OF_MEMORY);
        }
        let start = scratch.slot::<u8>(0).address();
        let bytes = [self.bytes(start + len as u64), self.block.clone()].concat();
        let at = scratch.put(&bytes)?;
        Ok((scratch, at))
    }
}
