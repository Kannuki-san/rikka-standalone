use std::collections::HashMap;
use std::ops::Range;

use rikka_nt_image::{Protection, WrappedSection, WrapperBuilder};
use rikka_nt_ring0_abi::{KERNEL_NAME, PAGE_LEN};

use crate::Result;
use crate::program::{Program, Segment};

/// The kernel as it lies in memory: an image of Windows, in which drivers find
/// what it has for them as they do in any other.
#[derive(Clone, Debug)]
pub struct KernelImage {
    pub bytes: Vec<u8>,
    pub segments: Vec<Segment>,
    /// The address it starts at.
    pub entry: u64,
    /// The addresses of what it has for drivers.
    pub exports: HashMap<String, u64>,
    /// The addresses of the [`KernelImage::LOAN_LEN`] bytes for each thing that
    /// is lent to it.
    pub loans: HashMap<String, u64>,
}

fn version() -> [u16; 4] {
    let mut parts = env!("CARGO_PKG_VERSION").split('.');
    [(); 4].map(|()| parts.next().and_then(|part| part.parse().ok()).unwrap_or(0))
}

fn section_of(segment: &Segment) -> WrappedSection {
    let name = match (segment.executes, segment.writes) {
        (true, _) => ".text",
        (false, true) => ".data",
        (false, false) => ".rdata",
    };
    WrappedSection {
        name,
        address: segment.range.start as u32,
        len: (segment.range.end - segment.range.start) as u32,
        protection: Protection {
            read: true,
            write: segment.writes,
            execute: segment.executes,
        },
    }
}

fn add(bytes: &mut Vec<u8>, more: &[u8]) -> Range<u64> {
    let start = bytes.len() as u64;
    bytes.extend(more);
    start..bytes.len() as u64
}

impl KernelImage {
    /// How much room there is for something lent: a jump to a function, or the
    /// value of a variable.
    pub const LOAN_LEN: usize = 16;

    /// Lays out the file of the kernel for an address, with room for what is
    /// lent to it under names it does not have itself.
    ///
    /// # Errors
    ///
    /// Fails when it is not a program that can be moved, or is damaged.
    pub fn load(file: &[u8], base: u64, lent: &[String]) -> Result<Self> {
        const PROGRAM_AT: u64 = WrapperBuilder::HEADERS_LEN as u64;
        let program = Program::lay_out(file, base + PROGRAM_AT)?.shifted_by(PROGRAM_AT);
        let Program {
            mut bytes,
            mut segments,
            entry,
            exports,
        } = program;
        let exports: HashMap<_, _> = exports.into_iter().collect();
        let lent = lent.iter().filter(|name| !exports.contains_key(*name));
        let loans = Self::make_room(lent, &mut bytes, &mut segments);
        let named = exports.iter().chain(&loans);
        let wrapper = WrapperBuilder::new(KERNEL_NAME, version(), base, entry as u32)
            .sections(segments.iter().map(section_of))
            .exports(named.map(|(name, at)| (name.clone(), *at as u32)))
            .build();
        bytes[..wrapper.headers.len()].copy_from_slice(&wrapper.headers);
        let tables = add(&mut bytes, &wrapper.tables);
        segments.extend([0..PROGRAM_AT, tables].map(|range| Segment {
            range,
            writes: false,
            executes: false,
        }));
        let placed = |named: HashMap<String, u64>| {
            let named = named.into_iter();
            named.map(|(name, at)| (name, base + at)).collect()
        };
        Ok(Self {
            bytes,
            segments,
            entry: base + entry,
            exports: placed(exports),
            loans: placed(loans),
        })
    }

    fn make_room<'a>(
        lent: impl Iterator<Item = &'a String>,
        bytes: &mut Vec<u8>,
        segments: &mut Vec<Segment>,
    ) -> HashMap<String, u64> {
        const NOTHING_LENT: u8 = 0xcc;
        let places = (bytes.len() as u64..).step_by(Self::LOAN_LEN);
        let loans: HashMap<_, _> = lent.cloned().zip(places).collect();
        let len = (loans.len() * Self::LOAN_LEN).next_multiple_of(PAGE_LEN as usize);
        if len != 0 {
            segments.push(Segment {
                range: add(bytes, &vec![NOTHING_LENT; len]),
                writes: false,
                executes: true,
            });
        }
        loans
    }
}
