use std::collections::VecDeque;
use std::sync::Arc;

use ash::vk;
use gpu_allocator::MemoryLocation;

use super::{Buffer, Device, Error, Timeline};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Slice {
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    pub(crate) address: u64,
    pub(crate) mapped: *mut u8,
}

const LINE: usize = 64;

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
        let all = self.0.as_mut_ptr().cast::<u8>();
        let all = unsafe { std::slice::from_raw_parts_mut(all, self.0.len() * LINE) };
        all[at..at + bytes.len()].copy_from_slice(bytes);
    }

    pub(crate) fn copy_to(&self, slice: &Slice, len: usize) {
        use std::arch::x86_64::{__m128i, _mm_load_si128, _mm_stream_si128};
        assert!((slice.mapped as usize).is_multiple_of(LINE));
        let from = self.0[..len.div_ceil(LINE)].as_ptr().cast::<__m128i>();
        let to = slice.mapped.cast::<__m128i>();
        for index in 0..len.next_multiple_of(LINE) / size_of::<__m128i>() {
            unsafe { _mm_stream_si128(to.add(index), _mm_load_si128(from.add(index))) };
        }
    }
}

unsafe impl Send for Slice {}

#[derive(Debug)]
pub(crate) struct Ring {
    timeline: Arc<Timeline>,
    usage: vk::BufferUsageFlags,
    block_len: u64,
    current: Option<Buffer>,
    at: u64,
    full: Vec<Buffer>,
    waiting: VecDeque<(u64, Buffer)>,
}

impl Ring {
    pub(crate) fn new(
        timeline: Arc<Timeline>,
        usage: vk::BufferUsageFlags,
        block_len: u64,
    ) -> Self {
        Self {
            timeline,
            usage,
            block_len,
            current: None,
            at: 0,
            full: Vec::new(),
            waiting: VecDeque::new(),
        }
    }

    pub(crate) fn base(&self) -> u64 {
        self.current.as_ref().map_or(0, |buffer| buffer.address)
    }

    pub(crate) fn take(
        &mut self,
        device: &Device,
        len: u64,
        alignment: u64,
    ) -> Result<(Slice, bool), Error> {
        let len = len.next_multiple_of(LINE as u64);
        let mut at = self.at.next_multiple_of(alignment.max(LINE as u64));
        let fits = self
            .current
            .as_ref()
            .is_some_and(|buffer| at + len <= buffer.len);
        if !fits {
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
                    MemoryLocation::CpuToGpu,
                )?,
            };
            self.current = Some(block);
            at = 0;
        }
        self.at = at + len;
        let block = self.current.as_ref().ok_or(Error::NoGpu)?;
        let mapped = block.mapped.ok_or(Error::NoGpu)?;
        let slice = Slice {
            buffer: block.raw,
            offset: at,
            address: block.address + at,
            mapped: (mapped + at) as *mut u8,
        };
        Ok((slice, !fits))
    }

    pub(crate) fn submitted(&mut self, count: u64) {
        let full = self.full.drain(..).chain(self.current.take());
        self.waiting.extend(full.map(|buffer| (count, buffer)));
        self.at = 0;
    }
}
