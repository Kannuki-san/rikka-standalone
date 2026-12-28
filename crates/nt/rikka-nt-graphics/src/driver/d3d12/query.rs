use std::ops::Range;

use ash::vk;
use rikka_nt_kernel::subsystem::User;

use super::device::Owner;
use super::heap::Bytes;
use super::list::{EVERYTHING, Recording};
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::gpu::{Device, Error};
use crate::kmt::structures;

structures! {
    CreateHeap {
        kind: u32,
        count: u32,
        mask: u32,
    }
}

#[derive(Debug)]
pub(super) struct QueryHeap {
    pool: vk::QueryPool,
}

mod kind {
    pub(super) const OCCLUSION: u32 = 0;
    pub(super) const ANY: u32 = 1;
    pub(super) const TIMESTAMP: u32 = 2;
    pub(super) const STATISTICS: u32 = 3;
    pub(super) const FIRST_STREAM: u32 = 4;
    pub(super) const LAST_STREAM: u32 = 7;
    pub(super) const DECODING: u32 = 8;
}

impl QueryHeap {
    fn new(device: &Device, asked: &CreateHeap) -> Result<Self, Error> {
        const ALL_STATISTICS: u32 = 0x7ff;
        const DECODING: u32 = 4;
        let kind = match asked.kind {
            DECODING => {
                return Ok(Self {
                    pool: vk::QueryPool::null(),
                });
            }
            0 => vk::QueryType::OCCLUSION,
            2 => vk::QueryType::PIPELINE_STATISTICS,
            3 => vk::QueryType::TRANSFORM_FEEDBACK_STREAM_EXT,
            _ => vk::QueryType::TIMESTAMP,
        };
        let mut information = vk::QueryPoolCreateInfo::default()
            .query_type(kind)
            .query_count(asked.count);
        if kind == vk::QueryType::PIPELINE_STATISTICS {
            information = information
                .pipeline_statistics(vk::QueryPipelineStatisticFlags::from_raw(ALL_STATISTICS));
        }
        let pool = unsafe { device.raw.create_query_pool(&information, None)? };
        unsafe { device.raw.reset_query_pool(pool, 0, asked.count) };
        Ok(Self { pool })
    }

    pub(super) fn begin(&self, recording: &Recording, kind: u32, index: u32) {
        if kind == kind::DECODING {
            return;
        }
        let (device, commands) = (recording.device, recording.commands);
        let control = if kind == kind::OCCLUSION {
            vk::QueryControlFlags::PRECISE
        } else {
            vk::QueryControlFlags::empty()
        };
        unsafe {
            device
                .raw
                .cmd_reset_query_pool(commands, self.pool, index, 1);
            if let kind::FIRST_STREAM..=kind::LAST_STREAM = kind {
                let begin = device.streams.fp().cmd_begin_query_indexed_ext;
                begin(
                    commands,
                    self.pool,
                    index,
                    control,
                    kind - kind::FIRST_STREAM,
                );
            } else {
                device
                    .raw
                    .cmd_begin_query(commands, self.pool, index, control);
            }
        }
    }

    pub(super) fn end(&self, recording: &Recording, kind: u32, index: u32) {
        let (device, commands) = (recording.device, recording.commands);
        unsafe {
            match kind {
                kind::DECODING => {}
                kind::TIMESTAMP => {
                    let stage = vk::PipelineStageFlags2::ALL_COMMANDS;
                    device
                        .raw
                        .cmd_reset_query_pool(commands, self.pool, index, 1);
                    device
                        .raw
                        .cmd_write_timestamp2(commands, stage, self.pool, index);
                }
                kind::FIRST_STREAM..=kind::LAST_STREAM => {
                    let end = device.streams.fp().cmd_end_query_indexed_ext;
                    end(commands, self.pool, index, kind - kind::FIRST_STREAM);
                }
                _ => device.raw.cmd_end_query(commands, self.pool, index),
            }
        }
    }

    pub(super) fn resolve(
        &self,
        recording: &mut Recording,
        kind: u32,
        range: Range<u32>,
        to: &Bytes,
        offset: u64,
    ) -> Result<(), Error> {
        const WORD_LEN: u64 = 8;
        if kind == kind::DECODING {
            const DECODING_LEN: u64 = 32;
            let len = range.len() as u64 * DECODING_LEN;
            unsafe {
                let raw = &recording.device.raw;
                raw.cmd_fill_buffer(recording.commands, to.buffer, to.offset + offset, len, 0);
            }
            return Ok(());
        }
        let step = match kind {
            kind::STATISTICS => 11 * WORD_LEN,
            kind::FIRST_STREAM..=kind::LAST_STREAM => 2 * WORD_LEN,
            _ => WORD_LEN,
        };
        let count = range.len() as u32;
        let copy = |recording: &Recording, buffer: vk::Buffer, at: u64| unsafe {
            recording.device.raw.cmd_copy_query_pool_results(
                recording.commands,
                self.pool,
                range.start,
                count,
                buffer,
                at,
                step,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            );
        };
        if kind != kind::ANY {
            copy(recording, to.buffer, to.offset + offset);
            return Ok(());
        }
        let (device, commands) = (recording.device, recording.commands);
        let counts = recording
            .pool
            .own_scratch(device, u64::from(count) * WORD_LEN)?;
        copy(recording, counts.buffer, counts.offset);
        recording.barrier(EVERYTHING);
        device.tell_any_samples(commands, counts.address, to.address + offset, count);
        recording.restore_compute();
        recording.barrier(EVERYTHING);
        Ok(())
    }
}

pub(super) fn create(owner: Owner, request: User<CreateHeap>, slot: Slot<QueryHeap>) -> u32 {
    let made = || -> Result<(), Error> {
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let heap = QueryHeap::new(device, &request.read()?)?;
        Ok(slot.put(Some(Box::new(heap)))?)
    };
    result::made(made())
}

pub(super) fn destroy(owner: Owner, slot: Slot<QueryHeap>) {
    if let (Some(state), Some(heap)) = (owner.get(), slot.take()) {
        unsafe { state.gpu.raw.destroy_query_pool(heap.pool, None) };
    }
}
