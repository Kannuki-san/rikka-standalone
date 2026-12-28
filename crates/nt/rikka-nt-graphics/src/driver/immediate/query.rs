use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use ash::vk;
use gpu_allocator::MemoryLocation;
use rikka_sync::Mutex;

use super::context::Context;
use super::counting::{Counted, Counter, Counters};
use crate::gpu::{Buffer, Device, Error, Timeline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Question {
    Event,
    Samples { is_count: bool },
    Timestamp,
    Frequency,
    Statistics(usize),
    Stream { number: u32, is_count: bool },
}

impl Question {
    fn from_number(number: u32) -> Self {
        match number {
            1 => Self::Samples { is_count: true },
            2 => Self::Timestamp,
            3 => Self::Frequency,
            4 => Self::Statistics(8),
            5 => Self::Samples { is_count: false },
            6 | 7 => Self::Stream {
                number: 0,
                is_count: number == 6,
            },
            8 => Self::Statistics(11),
            9..=12 => Self::Stream {
                number: number - 9,
                is_count: true,
            },
            13..=16 => Self::Stream {
                number: number - 13,
                is_count: false,
            },
            _ => Self::Event,
        }
    }

    fn counted(self) -> Option<Counted> {
        match self {
            Self::Event | Self::Frequency => None,
            Self::Samples { .. } => Some(Counted::Samples),
            Self::Timestamp => Some(Counted::Time),
            Self::Statistics(_) => Some(Counted::Statistics),
            Self::Stream { number, .. } => Some(Counted::Stream(number)),
        }
    }

    fn spans(self) -> bool {
        matches!(
            self,
            Self::Samples { .. } | Self::Statistics(_) | Self::Stream { .. }
        )
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Query {
    question: Question,
    counters: Mutex<Vec<Arc<Counter>>>,
    predicate: Option<Buffer>,
    ended: AtomicU64,
    asked: AtomicU32,
    reached: AtomicU32,
    is_flushed: AtomicBool,
}

impl Query {
    pub(in crate::driver) fn new(device: &Device, number: u32) -> Result<Self, Error> {
        let question = Question::from_number(number);
        let predicate = if question == (Question::Samples { is_count: false }) {
            let usage = vk::BufferUsageFlags::CONDITIONAL_RENDERING_EXT
                | vk::BufferUsageFlags::TRANSFER_DST;
            Some(Buffer::new(device, 4, usage, MemoryLocation::GpuOnly)?)
        } else {
            None
        };
        Ok(Self {
            question,
            counters: Mutex::default(),
            predicate,
            ended: AtomicU64::new(0),
            asked: AtomicU32::new(0),
            reached: AtomicU32::new(0),
            is_flushed: AtomicBool::new(false),
        })
    }

    pub(in crate::driver) fn destroy(self, device: &Device, counters: &mut Counters) {
        if let Some(what) = self.question.counted() {
            counters.release(what, 0, self.counters.into_inner());
        }
        if let Some(predicate) = self.predicate {
            predicate.destroy(device);
        }
    }

    pub(in crate::driver) fn counted(&self) -> Option<Counted> {
        self.question.counted()
    }

    pub(in crate::driver) fn add(&self, counter: Arc<Counter>) {
        self.counters.lock().push(counter);
    }

    pub(in crate::driver) fn predicate(&self) -> Option<vk::Buffer> {
        let is_simple = self.counters.lock().len() == 1;
        Some(self.predicate.as_ref().filter(|_| is_simple)?.raw)
    }

    fn restart(&self, context: &mut Context) {
        let before = std::mem::take(&mut *self.counters.lock());
        if let Some(what) = self.question.counted() {
            let submission = context.submission();
            context.counters.release(what, submission, before);
        }
    }

    pub(in crate::driver) fn begin(&'static self, context: &mut Context) {
        if let Some(what) = self.question.counted().filter(|_| self.question.spans()) {
            if let Some(commands) = context.current() {
                context.close_counters(commands, Some(what));
            }
            self.restart(context);
            context.activate(self);
        }
    }

    pub(in crate::driver) fn end(&'static self, context: &mut Context) -> Result<(), Error> {
        let device = context.device;
        let raw = &device.raw;
        let commands = context.commands()?;
        if let Some(what) = self.question.counted().filter(|_| self.question.spans()) {
            context.close_counters(commands, Some(what));
            context.deactivate(self);
        } else if self.question == Question::Timestamp {
            self.restart(context);
            let counter = context.counters.take(device, Counted::Time)?;
            let stage = vk::PipelineStageFlags2::ALL_COMMANDS;
            unsafe { raw.cmd_write_timestamp2(commands, stage, counter.pool, counter.index) };
            self.add(Arc::new(counter));
        }
        if let Some(to) = self.predicate() {
            let counter = self.counters.lock()[0].clone();
            let commands = context.plain_commands()?;
            let waits = vk::QueryResultFlags::WAIT;
            unsafe {
                raw.cmd_copy_query_pool_results(
                    commands,
                    counter.pool,
                    counter.index,
                    1,
                    to,
                    0,
                    4,
                    waits,
                );
            }
            context.show_everything()?;
        }
        self.ended.store(context.submission(), Ordering::Relaxed);
        self.reached.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub(in crate::driver) fn legacy_len(&self) -> usize {
        match self.question {
            Question::Timestamp | Question::Frequency => size_of::<u64>(),
            _ => size_of::<u32>(),
        }
    }

    pub(in crate::driver) fn note_end(&self) {
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.is_flushed.store(false, Ordering::Relaxed);
    }

    pub(in crate::driver) fn needs_flush(&self) -> bool {
        !self.is_flushed.swap(true, Ordering::Relaxed)
    }

    pub(in crate::driver) fn answer(
        &self,
        device: &Device,
        timeline: &Timeline,
    ) -> Result<Option<Vec<u8>>, Error> {
        if self.question == Question::Frequency {
            const NANOSECONDS: f64 = 1e9;
            let period = f64::from(device.gpu.properties.limits.timestamp_period);
            let mut bytes = ((NANOSECONDS / period) as u64).to_le_bytes().to_vec();
            bytes.extend([0; 8]);
            return Ok(Some(bytes));
        }
        let is_recorded =
            self.reached.load(Ordering::Acquire) == self.asked.load(Ordering::Relaxed);
        if !is_recorded || !timeline.is_finished(self.ended.load(Ordering::Relaxed)) {
            return Ok(None);
        }
        Ok(Some(match self.question {
            Question::Event | Question::Frequency => 1u32.to_le_bytes().to_vec(),
            Question::Samples { is_count: true } | Question::Timestamp => {
                bytes_of(&self.counters::<1>(device)?)
            }
            Question::Samples { is_count: false } => {
                let [count] = self.counters(device)?;
                u32::from(count != 0).to_le_bytes().to_vec()
            }
            Question::Statistics(count) => bytes_of(&self.counters::<11>(device)?[..count]),
            Question::Stream { is_count, .. } => {
                let counters: [u64; 2] = self.counters(device)?;
                if is_count {
                    bytes_of(&counters)
                } else {
                    u32::from(counters[0] < counters[1]).to_le_bytes().to_vec()
                }
            }
        }))
    }

    fn counters<const N: usize>(&self, device: &Device) -> Result<[u64; N], Error> {
        let how = vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT;
        let mut sums = [0; N];
        for counter in &*self.counters.lock() {
            let mut values = [[0; N]];
            unsafe {
                device
                    .raw
                    .get_query_pool_results(counter.pool, counter.index, &mut values, how)?;
            }
            for (sum, value) in sums.iter_mut().zip(values[0]) {
                *sum += value;
            }
        }
        Ok(sums)
    }
}

fn bytes_of(values: &[u64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}
