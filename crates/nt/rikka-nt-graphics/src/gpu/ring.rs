use std::collections::{BTreeSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

use rikka_vulkan::vk;
use rikka_vulkan_memory::Placement;

use super::{Buffer, Device, Error, HeapPlace, HeapRoom, Heaps, Timeline, put_descriptor};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Slice {
    pub(crate) offset: u64,
    pub(crate) address: u64,
    pub(crate) mapped: *mut u8,
}

impl Slice {
    pub(crate) fn of(block: &Buffer, offset: u64) -> Self {
        let mapped = block.mapped.map(|mapped| (mapped + offset) as *mut u8);
        Self {
            offset,
            address: block.address + offset,
            mapped: mapped.unwrap_or(std::ptr::null_mut()),
        }
    }
}

pub(crate) const LINE: usize = 64;

#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
struct Line([u8; LINE]);

#[derive(Debug, Default)]
pub(crate) struct Draft(Vec<Line>);

impl Draft {
    pub(crate) fn new(len: usize) -> Self {
        Self(vec![Line([0; LINE]); len.div_ceil(LINE)])
    }

    pub(crate) fn write(&mut self, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= self.0.len() * LINE);
        unsafe { put_descriptor(bytes, self.0.as_mut_ptr().cast::<u8>().add(at)) };
    }

    pub(crate) fn copy_to(&self, slice: &Slice, lines: &[Range<usize>]) {
        use std::arch::x86_64::{__m128i, _mm_load_si128, _mm_stream_si128};
        const PARTS: usize = LINE / size_of::<__m128i>();
        assert!((slice.mapped as usize).is_multiple_of(LINE));
        for run in lines {
            for (index, line) in run.clone().zip(&self.0[run.clone()]) {
                let from = std::ptr::from_ref(line).cast::<__m128i>();
                let to = slice.mapped.cast::<__m128i>();
                for part in 0..PARTS {
                    unsafe {
                        let bytes = _mm_load_si128(from.add(part));
                        _mm_stream_si128(to.add(index * PARTS + part), bytes);
                    }
                }
            }
        }
    }
}

pub(crate) fn lines_of(parts: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let lines = parts.flat_map(|part| part.start / LINE..part.end.div_ceil(LINE));
    let lines: BTreeSet<usize> = lines.collect();
    let mut runs: Vec<Range<usize>> = Vec::new();
    for line in lines {
        match runs.last_mut() {
            Some(run) if run.end == line => run.end += 1,
            _ => runs.push(line..line + 1),
        }
    }
    runs
}

unsafe impl Send for Slice {}

#[derive(Debug)]
pub(crate) struct Ring {
    timeline: Arc<Timeline>,
    usage: vk::BufferUsageFlags2,
    block_len: u64,
    head: u64,
    current: Option<Buffer>,
    at: u64,
    full: Vec<Buffer>,
    waiting: VecDeque<(u64, Buffer)>,
}

impl Ring {
    pub(crate) fn new(
        timeline: Arc<Timeline>,
        usage: vk::BufferUsageFlags2,
        block_len: u64,
    ) -> Self {
        Self {
            timeline,
            usage,
            block_len,
            head: 0,
            current: None,
            at: 0,
            full: Vec::new(),
            waiting: VecDeque::new(),
        }
    }

    pub(crate) fn of_heaps(timeline: Arc<Timeline>, block_len: u64, reserve: u64) -> Self {
        Self {
            head: reserve.next_multiple_of(LINE as u64),
            ..Self::new(timeline, Heaps::usage(), block_len)
        }
    }

    pub(crate) fn place(&self) -> Option<HeapPlace> {
        let block = self.current.as_ref()?;
        Some(HeapPlace::of(block, self.head))
    }

    pub(crate) fn heap_room(&mut self, device: &Device, images: usize) -> Result<HeapRoom, Error> {
        let slice = self.take(device, device.heaps.len_of_images(images), LINE as u64)?;
        let place = self.place().ok_or(Error::NoGpu)?;
        Ok(HeapRoom { place, slice })
    }

    pub(crate) fn base(&self) -> u64 {
        self.current.as_ref().map_or(0, |buffer| buffer.address)
    }

    #[inline]
    pub(crate) fn take(
        &mut self,
        device: &Device,
        len: u64,
        alignment: u64,
    ) -> Result<Slice, Error> {
        let len = len.next_multiple_of(LINE as u64);
        let mut at = self.at.next_multiple_of(alignment.max(LINE as u64));
        let fits = self
            .current
            .as_ref()
            .is_some_and(|buffer| at + len <= buffer.len);
        if !fits {
            self.move_on(device, self.head + len)?;
            at = self.head;
        }
        self.at = at + len;
        let block = self.current.as_ref().ok_or(Error::NoGpu)?;
        block.mapped.ok_or(Error::NoGpu)?;
        Ok(Slice::of(block, at))
    }

    #[cold]
    fn move_on(&mut self, device: &Device, len: u64) -> Result<(), Error> {
        self.full.extend(self.current.take());
        let finished = self.timeline.finished();
        let reusable = self
            .waiting
            .iter()
            .position(|(count, buffer)| *count <= finished && buffer.len >= len);
        let block = match reusable.and_then(|index| self.waiting.remove(index)) {
            Some((_, block)) => block,
            None => Buffer::new(
                device,
                self.block_len.max(len),
                self.usage,
                Placement::Upload,
            )?,
        };
        self.current = Some(block);
        Ok(())
    }

    pub(crate) fn submitted(&mut self, count: u64) {
        let full = self.full.drain(..).chain(self.current.take());
        self.waiting.extend(full.map(|buffer| (count, buffer)));
        self.at = 0;
    }
}
