use std::arch::x86_64::{__cpuid_count, _xgetbv};
use std::sync::OnceLock;

use rikka_nt_abi::{Context, NtStatus, context_flags};

use super::User;

const LEGACY_LEN: usize = 512;
const HEADER_LEN: usize = 64;
const LONGEST: usize = 2688;
const X87_AND_SSE: u64 = 3;
pub(super) const PARTS: u64 = 0xe4;
const EXTENT_AT: u64 = 0x4d0;
const EXTENT_LEN: u64 = 0x18;
const ALIGNMENT: u64 = 64;

#[derive(Clone, Copy, Debug)]
struct Part {
    number: u32,
    at: usize,
    len: usize,
}

#[derive(Debug)]
struct Layout {
    features: u64,
    parts: Vec<Part>,
    len: usize,
}

impl Layout {
    fn get() -> &'static Self {
        static LAYOUT: OnceLock<Layout> = OnceLock::new();
        LAYOUT.get_or_init(Self::ask)
    }

    fn ask() -> Self {
        const LEAF: u32 = 0xd;
        let features = if is_x86_feature_detected!("avx") {
            unsafe { enabled_features() }
        } else {
            X87_AND_SSE
        };
        let parts: Vec<Part> = (2..u64::BITS)
            .filter(|number| features & PARTS & 1 << number != 0)
            .map(|number| {
                let told = __cpuid_count(LEAF, number);
                Part {
                    number,
                    at: told.ebx as usize,
                    len: told.eax as usize,
                }
            })
            .collect();
        let ends = parts.iter().map(|part| part.at + part.len);
        Self {
            features: features & (X87_AND_SSE | PARTS),
            len: ends.max().unwrap_or(LEGACY_LEN + HEADER_LEN).min(LONGEST),
            parts,
        }
    }
}

#[target_feature(enable = "xsave")]
unsafe fn enabled_features() -> u64 {
    unsafe { _xgetbv(0) }
}

pub(crate) fn describe(mut put: impl FnMut(usize, u32)) {
    const FEATURES_AT: usize = 0x00;
    const VOLATILE_FEATURES_AT: usize = 0x08;
    const LEN_AT: usize = 0x10;
    const PARTS_AT: usize = 0x18;
    const ALL_LEN_AT: usize = 0x228;
    const PART_LENS_AT: usize = 0x22c;
    const X87: Part = Part {
        number: 0,
        at: 0,
        len: 160,
    };
    const SSE: Part = Part {
        number: 1,
        at: 160,
        len: 256,
    };
    let layout = Layout::get();
    put(FEATURES_AT, layout.features as u32);
    put(VOLATILE_FEATURES_AT, layout.features as u32);
    put(LEN_AT, layout.len as u32);
    put(ALL_LEN_AT, layout.len as u32);
    for part in [X87, SSE].iter().chain(&layout.parts) {
        let number = part.number as usize;
        put(PARTS_AT + number * 8, part.at as u32);
        put(PARTS_AT + number * 8 + 4, part.len as u32);
        put(PART_LENS_AT + number * 4, part.len as u32);
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
pub(crate) struct Vectors([u8; LONGEST]);

impl Vectors {
    pub(crate) const INITIAL: Self = {
        const MXCSR_AT: usize = 24;
        const USUAL_MXCSR: [u8; 4] = 0x1f80u32.to_le_bytes();
        let mut area = [0; LONGEST];
        area[MXCSR_AT] = USUAL_MXCSR[0];
        area[MXCSR_AT + 1] = USUAL_MXCSR[1];
        Self(area)
    };

    pub(crate) fn first() -> &'static [u8] {
        static FIRST: Vectors = Vectors::INITIAL;
        if Layout::get().parts.is_empty() {
            &[]
        } else {
            FIRST.body()
        }
    }

    pub(super) fn of(machine: &libc::mcontext_t) -> Option<Self> {
        let area = LinuxArea::of(machine)?;
        let mut vectors = Self::INITIAL;
        let kept = area.len.min(Layout::get().len);
        unsafe {
            area.start
                .add(LEGACY_LEN)
                .copy_to_nonoverlapping(vectors.0.as_mut_ptr().add(LEGACY_LEN), kept - LEGACY_LEN);
        }
        vectors.settle();
        Some(vectors)
    }

    pub(super) fn give_to(&self, machine: &mut libc::mcontext_t) {
        let Some(area) = LinuxArea::of(machine) else {
            return;
        };
        let used = area.used();
        let own = self.used();
        unsafe {
            used.write_unaligned(used.read_unaligned() & !PARTS | own);
            for part in &Layout::get().parts {
                if own & 1 << part.number != 0 && part.at + part.len <= area.len {
                    let from = self.0.as_ptr().add(part.at);
                    area.start
                        .add(part.at)
                        .copy_from_nonoverlapping(from, part.len);
                }
            }
        }
    }

    fn used(&self) -> u64 {
        self.0[LEGACY_LEN..]
            .first_chunk()
            .map_or(0, |used| u64::from_le_bytes(*used))
    }

    fn settle(&mut self) {
        let used = self.used() & PARTS & Layout::get().features;
        self.0[LEGACY_LEN..LEGACY_LEN + HEADER_LEN].fill(0);
        self.0[LEGACY_LEN..LEGACY_LEN + size_of::<u64>()].copy_from_slice(&used.to_le_bytes());
    }

    fn body(&self) -> &[u8] {
        &self.0[LEGACY_LEN..Layout::get().len]
    }

    pub(crate) fn behind(at: User<Context>, flags: u32) -> Result<Option<Self>, NtStatus> {
        if flags & context_flags::XSTATE != context_flags::XSTATE {
            return Ok(None);
        }
        let extent = at.cast::<u8>().byte_offset(EXTENT_AT as usize);
        let Some((area, len)) = area_of(extent)? else {
            return Ok(None);
        };
        let mut vectors = Self::INITIAL;
        let len = len.min(vectors.body().len());
        vectors.0[LEGACY_LEN..LEGACY_LEN + len].copy_from_slice(&area.read_all(len)?);
        vectors.settle();
        Ok(Some(vectors))
    }

    pub(crate) fn put_behind(&self, at: User<Context>, flags: u32) -> Result<(), NtStatus> {
        if flags & context_flags::XSTATE != context_flags::XSTATE {
            return Ok(());
        }
        self.put_at(at.cast::<u8>().byte_offset(EXTENT_AT as usize))
    }

    pub(crate) fn put_at(&self, extent: User<u8>) -> Result<(), NtStatus> {
        if let Some((area, len)) = area_of(extent)? {
            let body = self.body();
            area.write_all(&body[..len.min(body.len())])?;
        }
        Ok(())
    }
}

fn area_of(extent: User<u8>) -> Result<Option<(User<u8>, usize)>, NtStatus> {
    const AREA_AT: usize = 0x10;
    let [offset, len] = extent.byte_offset(AREA_AT).cast::<[u32; 2]>().read()?;
    if (len as usize) < HEADER_LEN {
        return Ok(None);
    }
    let start = extent.address().wrapping_add_signed((offset as i32).into());
    Ok(Some((User::new(start), len as usize)))
}

struct LinuxArea {
    start: *mut u8,
    len: usize,
}

impl LinuxArea {
    fn of(machine: &libc::mcontext_t) -> Option<Self> {
        const TOLD_AT: usize = 464;
        const LEN_AT: usize = 480;
        const IS_EXTENDED: u32 = 0x4650_5853;
        let start = machine.fpregs.cast::<u8>();
        if start.is_null() || Layout::get().parts.is_empty() {
            return None;
        }
        let told = |at: usize| unsafe { start.add(at).cast::<u32>().read_unaligned() };
        (told(TOLD_AT) == IS_EXTENDED).then(|| Self {
            start,
            len: told(LEN_AT) as usize,
        })
    }

    fn used(&self) -> *mut u64 {
        unsafe { self.start.add(LEGACY_LEN).cast() }
    }
}

pub(super) fn push(
    context: &Context,
    vectors: Option<&Vectors>,
    frame_len: u64,
) -> Result<u64, NtStatus> {
    let before_extent = (EXTENT_AT as u32).wrapping_neg();
    let mut described = *context;
    let (frame, area) = match vectors {
        Some(vectors) => {
            let body = vectors.body();
            let area = (context.rsp - body.len() as u64) & !(ALIGNMENT - 1);
            User::<u8>::new(area).write_all(body)?;
            described.flags |= context_flags::XSTATE;
            let frame = (area - frame_len) & !(ALIGNMENT - 1);
            (
                frame,
                [(area - frame - EXTENT_AT) as u32, body.len() as u32],
            )
        }
        None => {
            let frame = (context.rsp - frame_len) & !(ALIGNMENT - 1);
            (frame, [EXTENT_LEN as u32, 0])
        }
    };
    let [offset, len] = area;
    let extent = [
        before_extent,
        EXTENT_AT as u32 + offset + len,
        before_extent,
        EXTENT_AT as u32,
        offset,
        len,
    ];
    User::new(frame).write(described)?;
    User::new(frame + EXTENT_AT).write(extent)?;
    Ok(frame)
}
