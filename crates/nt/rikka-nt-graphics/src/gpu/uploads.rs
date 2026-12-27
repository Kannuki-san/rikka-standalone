use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ash::vk;
use gpu_allocator::MemoryLocation;

use super::{Buffer, Device, Error, Slice, Timeline};

const BLOCK_LEN: u64 = 8 << 20;
const ALIGNMENT: u64 = 256;

#[derive(Debug)]
struct Block {
    buffer: Buffer,
    used: AtomicU64,
}

#[derive(Debug)]
pub(crate) struct Upload {
    pub(crate) slice: Slice,
    len: u64,
    block: Arc<Block>,
}

impl Upload {
    pub(crate) fn slice_len(&self) -> u64 {
        self.len
    }

    pub(crate) fn use_in(&self, submission: u64) {
        self.block.used.fetch_max(submission, Ordering::Relaxed);
    }
}

#[derive(Debug)]
pub(crate) struct Uploads {
    timeline: Arc<Timeline>,
    current: Option<Arc<Block>>,
    at: u64,
    others: VecDeque<Arc<Block>>,
}

impl Uploads {
    pub(crate) fn new(timeline: Arc<Timeline>) -> Self {
        Self {
            timeline,
            current: None,
            at: 0,
            others: VecDeque::new(),
        }
    }

    fn reuse(&mut self, device: &Device) -> Option<Arc<Block>> {
        const MOST_SPARE: usize = 4;
        let mut found = None;
        let mut spare = 0;
        for _ in 0..self.others.len() {
            let mut block = self.others.pop_front()?;
            let is_free = Arc::get_mut(&mut block)
                .is_some_and(|block| self.timeline.is_finished(*block.used.get_mut()));
            if !is_free {
                self.others.push_back(block);
            } else if found.is_none() && block.buffer.len <= BLOCK_LEN {
                found = Some(block);
            } else if spare < MOST_SPARE && block.buffer.len <= BLOCK_LEN {
                spare += 1;
                self.others.push_back(block);
            } else if let Some(block) = Arc::into_inner(block) {
                block.buffer.destroy(device);
            }
        }
        found
    }

    pub(crate) fn take(&mut self, device: &Device, len: u64) -> Result<Upload, Error> {
        let at = self.at.next_multiple_of(ALIGNMENT);
        let fitting = self
            .current
            .as_ref()
            .filter(|block| at + len <= block.buffer.len);
        let (block, at) = if let Some(block) = fitting {
            (block.clone(), at)
        } else {
            self.others.extend(self.current.take());
            let known = if len <= BLOCK_LEN {
                self.reuse(device)
            } else {
                None
            };
            let block = match known {
                Some(block) => block,
                None => Arc::new(Block {
                    buffer: Buffer::new(
                        device,
                        len.max(BLOCK_LEN),
                        vk::BufferUsageFlags::TRANSFER_SRC
                            | vk::BufferUsageFlags::VERTEX_BUFFER
                            | vk::BufferUsageFlags::INDEX_BUFFER,
                        MemoryLocation::CpuToGpu,
                    )?,
                    used: AtomicU64::new(0),
                }),
            };
            self.current = Some(block.clone());
            (block, 0)
        };
        self.at = at + len;
        let mapped = block.buffer.mapped.ok_or(Error::NoGpu)?;
        Ok(Upload {
            slice: Slice {
                buffer: block.buffer.raw,
                offset: at,
                address: block.buffer.address + at,
                mapped: (mapped + at) as *mut u8,
            },
            len,
            block,
        })
    }

    pub(crate) fn close(&mut self, device: &Device) {
        self.at = 0;
        for block in self.others.drain(..).chain(self.current.take()) {
            if let Some(block) = Arc::into_inner(block) {
                block.buffer.destroy(device);
            }
        }
    }
}
