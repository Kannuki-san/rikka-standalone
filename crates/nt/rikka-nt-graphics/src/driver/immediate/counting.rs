use std::collections::VecDeque;
use std::sync::Arc;

use rikka_vulkan::vk;

use super::context::Context;
use super::query::Query;
use crate::gpu::{Device, Error, Timeline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::driver) enum Counted {
    Samples,
    Statistics,
    Time,
    Stream(u32),
}

const KINDS: usize = 7;

impl Counted {
    fn index(self) -> usize {
        match self {
            Self::Samples => 0,
            Self::Statistics => 1,
            Self::Time => 2,
            Self::Stream(number) => 3 + number as usize,
        }
    }

    fn describe(self) -> vk::QueryPoolCreateInfo<'static> {
        const ALL_STATISTICS: u32 = 0x7ff;
        let information = vk::QueryPoolCreateInfo::default();
        match self {
            Self::Samples => information.query_type(vk::QueryType::OCCLUSION),
            Self::Statistics => information
                .query_type(vk::QueryType::PIPELINE_STATISTICS)
                .pipeline_statistics(vk::QueryPipelineStatisticFlags::from_raw(ALL_STATISTICS)),
            Self::Time => information.query_type(vk::QueryType::TIMESTAMP),
            Self::Stream(_) => information.query_type(vk::QueryType::TRANSFORM_FEEDBACK_STREAM_EXT),
        }
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Counter {
    pub(in crate::driver) pool: vk::QueryPool,
    pub(in crate::driver) index: u32,
}

#[derive(Debug, Default)]
struct Pool {
    pools: Vec<vk::QueryPool>,
    free: Vec<Counter>,
    waiting: VecDeque<(u64, Counter)>,
    open: Option<Arc<Counter>>,
}

#[derive(Debug)]
pub(in crate::driver) struct Counters {
    timeline: Arc<Timeline>,
    pools: [Pool; KINDS],
    active: Vec<&'static Query>,
}

impl Counters {
    pub(in crate::driver) fn new(timeline: Arc<Timeline>) -> Self {
        Self {
            timeline,
            pools: Default::default(),
            active: Vec::new(),
        }
    }

    pub(in crate::driver) fn take(
        &mut self,
        device: &Device,
        what: Counted,
    ) -> Result<Counter, Error> {
        const LEN: u32 = 256;
        let pool = &mut self.pools[what.index()];
        while pool
            .waiting
            .front()
            .is_some_and(|(submission, _)| self.timeline.is_finished(*submission))
        {
            pool.free
                .extend(pool.waiting.pop_front().map(|(_, counter)| counter));
        }
        if pool.free.is_empty() {
            let information = what.describe().query_count(LEN);
            let new = unsafe { device.raw.create_query_pool(&information)? };
            pool.pools.push(new);
            pool.free
                .extend((0..LEN).rev().map(|index| Counter { pool: new, index }));
        }
        let counter = pool.free.pop().ok_or(Error::NoGpu)?;
        unsafe {
            device.raw.reset_query_pool(counter.pool, counter.index, 1);
        }
        Ok(counter)
    }

    pub(in crate::driver) fn release(
        &mut self,
        what: Counted,
        submission: u64,
        counters: impl IntoIterator<Item = Arc<Counter>>,
    ) {
        let waiting = &mut self.pools[what.index()].waiting;
        let unused = counters.into_iter().filter_map(Arc::into_inner);
        waiting.extend(unused.map(|counter| (submission, counter)));
    }

    pub(in crate::driver) fn destroy(&mut self, device: &Device) {
        for pool in &mut self.pools {
            for pool in pool.pools.drain(..) {
                unsafe { device.raw.destroy_query_pool(pool) };
            }
        }
    }
}

impl Context {
    pub(in crate::driver) fn open_counters(
        &mut self,
        commands: vk::CommandBuffer,
    ) -> Result<(), Error> {
        let device = self.device;
        for number in 0..self.counters.active.len() {
            let Some(what) = self.counters.active[number].counted() else {
                continue;
            };
            if self.counters.pools[what.index()].open.is_some() {
                continue;
            }
            let counter = self.counters.take(device, what)?;
            let Counter { pool, index } = counter;
            self.counters.pools[what.index()].open = Some(Arc::new(counter));
            let control = if what == Counted::Samples {
                vk::QueryControlFlags::PRECISE
            } else {
                vk::QueryControlFlags::empty()
            };
            if let Counted::Stream(stream) = what {
                unsafe {
                    device
                        .raw
                        .cmd_begin_query_indexed(commands, pool, index, control, stream)
                };
            } else {
                unsafe { device.raw.cmd_begin_query(commands, pool, index, control) };
            }
        }
        Ok(())
    }

    pub(in crate::driver) fn close_counters(
        &mut self,
        commands: vk::CommandBuffer,
        only: Option<Counted>,
    ) {
        let device = self.device;
        let Counters { pools, active, .. } = &mut self.counters;
        for query in active.iter() {
            let Some(what) = query
                .counted()
                .filter(|what| only.is_none_or(|one| one == *what))
            else {
                continue;
            };
            if let Some(counter) = &pools[what.index()].open {
                query.add(counter.clone());
            }
        }
        let kinds = active.iter().filter_map(|query| query.counted());
        for what in kinds {
            if only.is_some_and(|one| one != what) {
                continue;
            }
            let Some(counter) = pools[what.index()].open.take() else {
                continue;
            };
            let Counter { pool, index } = *counter;
            if let Counted::Stream(stream) = what {
                unsafe {
                    device
                        .raw
                        .cmd_end_query_indexed(commands, pool, index, stream)
                };
            } else {
                unsafe { device.raw.cmd_end_query(commands, pool, index) };
            }
        }
    }

    pub(in crate::driver) fn activate(&mut self, query: &'static Query) {
        self.counters.active.push(query);
        self.wants_counters = true;
    }

    pub(in crate::driver) fn deactivate(&mut self, query: &'static Query) {
        let active = &mut self.counters.active;
        active.retain(|one| !std::ptr::eq(*one, query));
        self.wants_counters = !active.is_empty();
    }
}
