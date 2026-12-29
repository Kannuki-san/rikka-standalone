use std::ops::Range;
use std::sync::Arc;

use rikka_text::{CurveBlob, CurveKey, GlyphRaster};
use rikka_vulkan::vk;

use crate::text::pending_uploads::PendingUploads;
use crate::text::residency::Residency;
use crate::text::word_ranges::WordRanges;
use rikka_gpu::core::barrier::MemoryAccess;
use rikka_gpu::core::buffer::GpuBuffer;
use rikka_gpu::core::copies::memory_copy;
use rikka_gpu::core::device::RenderDevice;
use rikka_gpu::core::frame_ctx::GpuFrameCtx;
use rikka_gpu::core::memory::Placement;
use rikka_gpu::core::staging::GatheredCopy;
use rikka_gpu::error::{Error, Result, Store};

const FIRST_WORDS: u32 = 1 << 15;
const MAX_WORDS: u32 = 1 << 24;
const WORD: vk::DeviceSize = size_of::<u32>() as vk::DeviceSize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CurveSlot {
    pub offset: u32,
    pub bounds: [f32; 4],
}

#[derive(Debug)]
pub(crate) struct EncodedCurves {
    words: Vec<u32>,
    bounds: [f32; 4],
}

impl EncodedCurves {
    pub(crate) fn encode(
        raster: &mut GlyphRaster,
        blob: &mut CurveBlob,
        key: CurveKey,
    ) -> Option<Self> {
        let header = raster.curves(key, blob)?;
        let bounds = header.bounds;
        Some(Self {
            words: blob.words().to_vec(),
            bounds: [bounds.x_min, bounds.y_min, bounds.x_max, bounds.y_max],
        })
    }
}

struct CurveEntry {
    range: Range<u32>,
    slot: CurveSlot,
}

pub(crate) struct CurveStore {
    device: Arc<RenderDevice>,
    curves: Residency<CurveKey, CurveEntry>,
    words: Vec<u32>,
    ranges: WordRanges,
    buffer: Option<GpuBuffer>,
    whole: bool,
    settled: bool,
    spans: PendingUploads<Range<u32>>,
    gathered: Vec<GatheredCopy>,
    staged: Vec<vk::DeviceMemoryCopyKHR<'static>>,
}

impl CurveStore {
    pub(crate) fn new(device: Arc<RenderDevice>) -> Self {
        let mut ranges = WordRanges::default();
        ranges.grow(FIRST_WORDS);
        Self {
            device,
            curves: Residency::default(),
            words: vec![0; FIRST_WORDS as usize],
            ranges,
            buffer: None,
            whole: false,
            settled: false,
            spans: PendingUploads::default(),
            gathered: Vec::new(),
            staged: Vec::new(),
        }
    }

    pub(crate) fn contains(&self, key: &CurveKey) -> bool {
        self.curves.contains(key)
    }

    pub(crate) fn acquire_n(
        &mut self,
        key: CurveKey,
        frame: u64,
        count: u32,
    ) -> Option<Option<CurveSlot>> {
        self.curves
            .acquire_n(key, frame, count)
            .map(|placed| placed.map(|placed| placed.slot))
    }

    pub(crate) fn release_n(&mut self, key: &CurveKey, count: u32) -> bool {
        self.curves.release_n(key, count)
    }

    pub(crate) fn release(&mut self, key: &CurveKey) -> bool {
        self.curves.release(key)
    }

    pub(crate) fn insert(
        &mut self,
        key: CurveKey,
        encoded: Option<EncodedCurves>,
        completed: u64,
        frame: u64,
    ) -> Result<()> {
        if self.curves.contains(&key) {
            return Ok(());
        }
        let Some(encoded) = encoded else {
            self.curves.remember_empty(key, frame, completed);
            return Ok(());
        };
        let range = self.allocate(encoded.words.len() as u32, completed)?;
        self.words[range.start as usize..range.end as usize].copy_from_slice(&encoded.words);
        self.spans.push(range.clone());
        let slot = CurveSlot {
            offset: range.start,
            bounds: encoded.bounds,
        };
        self.curves.place(key, CurveEntry { range, slot }, frame);
        Ok(())
    }

    pub(crate) fn record(&mut self, ctx: &mut GpuFrameCtx<'_>) -> Result<vk::DeviceAddress> {
        let ranges = &mut self.ranges;
        self.curves
            .sweep(ctx.frame_value, ctx.completed_value, |placed| {
                ranges.release(placed.range);
            });
        let needed = self.words.len() as vk::DeviceSize * WORD;
        let mut created = false;
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size() < needed)
        {
            let buffer = GpuBuffer::new(
                self.device.clone(),
                "rikka.glyph_curves",
                needed,
                Placement::Device,
            )?;
            created = true;
            match self.buffer.replace(buffer) {
                Some(old) => {
                    if !self.whole {
                        let new = self.buffer.as_ref().expect("buffer exists");
                        copy_contents(ctx, &old, new);
                    }
                    ctx.retire.defer(ctx.frame_value, Box::new(old));
                }
                None => self.whole = true,
            }
            self.settled = false;
        }
        self.upload(ctx, !created)?;
        Ok(self.buffer.as_ref().expect("store buffer exists").address())
    }

    pub(crate) fn commit(&mut self) {
        self.spans.commit();
        self.settled = true;
    }

    pub(crate) fn revert(&mut self) {
        self.spans.revert();
        if !self.settled {
            self.whole = true;
        }
    }

    fn allocate(&mut self, len: u32, completed: u64) -> Result<Range<u32>> {
        if let Some(range) = self.ranges.allocate(len) {
            return Ok(range);
        }
        if let Some(range) = self.evict_for(len, completed) {
            return Ok(range);
        }
        let capacity = self.ranges.capacity();
        let most = self.most_words();
        let needed = capacity.saturating_add(len);
        if needed > most {
            return Err(Error::Full(Store::GlyphCurves { words: most }));
        }
        let grown = capacity
            .saturating_mul(2)
            .max(needed)
            .checked_next_power_of_two()
            .map_or(most, |grown| grown.min(most));
        self.words.resize(grown as usize, 0);
        self.ranges.grow(grown);
        tracing::debug!("glyph curve store grew to {grown} words");
        Ok(self
            .ranges
            .allocate(len)
            .expect("grown store fits the blob"))
    }

    fn evict_for(&mut self, len: u32, completed: u64) -> Option<Range<u32>> {
        let mut evictable = self.curves.evictable(completed);
        while let Some(placed) = evictable.next_where(|_| true) {
            if self.ranges.release(placed.range) >= len
                && let Some(range) = self.ranges.allocate(len)
            {
                return Some(range);
            }
        }
        None
    }

    fn most_words(&self) -> u32 {
        (self.device.limits().max_storage_buffer_range / WORD as u32).min(MAX_WORDS)
    }

    fn upload(&mut self, ctx: &mut GpuFrameCtx<'_>, in_use: bool) -> Result<()> {
        if !self.whole && self.spans.pending().is_empty() {
            return Ok(());
        }
        self.gathered.clear();
        self.staged.clear();
        let home = self
            .buffer
            .as_ref()
            .expect("store buffer exists before upload")
            .address();
        let gather = |gathered: &mut Vec<GatheredCopy>, span: Range<u32>| {
            if span.is_empty() {
                return;
            }
            let offset = vk::DeviceSize::from(span.start) * WORD;
            gathered.push(GatheredCopy {
                from: offset,
                to: home + offset,
                size: vk::DeviceSize::from(span.end - span.start) * WORD,
            });
        };
        if self.whole {
            gather(&mut self.gathered, 0..self.ranges.used_end());
        } else {
            let pending = self.spans.pending_mut();
            pending.sort_unstable_by_key(|span| span.start);
            let mut open: Option<Range<u32>> = None;
            for span in pending.iter().filter(|span| !span.is_empty()) {
                match &mut open {
                    Some(current) if span.start <= current.end => {
                        current.end = current.end.max(span.end);
                    }
                    Some(current) => {
                        gather(&mut self.gathered, current.clone());
                        *current = span.clone();
                    }
                    None => open = Some(span.clone()),
                }
            }
            if let Some(current) = open {
                gather(&mut self.gathered, current);
            }
        }
        self.whole = false;
        self.spans.mark_sent();
        if self.gathered.is_empty() {
            return Ok(());
        }
        ctx.staging.stage_gathered(
            bytemuck::cast_slice(&self.words),
            &self.gathered,
            &mut self.staged,
        )?;
        ctx.begin_pass("rikka.glyph_curves");
        if in_use {
            ctx.memory_barrier(
                MemoryAccess::new(READ.stage, vk::AccessFlags2::NONE),
                WRITTEN,
            );
        }
        ctx.device.copy_memory(ctx.cmd, &self.staged);
        ctx.memory_barrier(WRITTEN, READ);
        ctx.end_pass();
        Ok(())
    }
}

const READ: MemoryAccess = MemoryAccess::new(
    vk::PipelineStageFlags2::FRAGMENT_SHADER,
    vk::AccessFlags2::SHADER_STORAGE_READ,
);

const WRITTEN: MemoryAccess = MemoryAccess::new(
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_WRITE,
);

fn copy_contents(ctx: &mut GpuFrameCtx<'_>, old: &GpuBuffer, new: &GpuBuffer) {
    ctx.memory_barrier(
        WRITTEN,
        MemoryAccess::new(WRITTEN.stage, vk::AccessFlags2::TRANSFER_READ),
    );
    let copy = memory_copy(old.address(), new.address(), old.size());
    ctx.device.copy_memory(ctx.cmd, &[copy]);
    ctx.memory_barrier(
        WRITTEN,
        MemoryAccess::new(WRITTEN.stage | READ.stage, WRITTEN.access | READ.access),
    );
}
