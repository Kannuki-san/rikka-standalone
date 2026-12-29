use rikka_vulkan::vk;

use crate::gpu::{Device, Error};
use crate::shared::{Held, Shared, SharedMemory};

#[derive(Debug)]
pub(in crate::driver) struct Following {
    memory: Held<SharedMemory>,
    timeline: vk::Semaphore,
}

impl Following {
    pub(in crate::driver) fn new(memory: &Shared<SharedMemory>, timeline: vk::Semaphore) -> Self {
        Self {
            memory: memory.hold(),
            timeline,
        }
    }

    pub(in crate::driver) fn join(
        device: &Device,
        memory: &Shared<SharedMemory>,
    ) -> Result<Option<Self>, Error> {
        let Some(order) = memory.order() else {
            return Ok(None);
        };
        let timeline = device.imported_timeline(order.timeline())?;
        Ok(Some(Self::new(memory, timeline)))
    }

    pub(in crate::driver) fn destroy(&self, device: &Device) {
        unsafe { device.raw.destroy_semaphore(self.timeline) };
    }
}

pub(super) fn in_order<R>(
    used: impl Iterator<Item = &'static Following>,
    submit: impl FnOnce(
        &[vk::SemaphoreSubmitInfo<'_>],
        &[vk::SemaphoreSubmitInfo<'_>],
    ) -> Result<R, Error>,
) -> Result<R, Error> {
    let mut used: Vec<_> = used
        .filter_map(|following| Some((following.memory.get()?, following.timeline)))
        .collect();
    used.sort_by_key(|(memory, _)| memory.identity());
    used.dedup_by_key(|(memory, _)| memory.identity());
    let places: Vec<_> = used
        .iter()
        .filter_map(|(memory, timeline)| Some((memory.order()?.next(), *timeline)))
        .collect();
    let at = |timeline, value| {
        vk::SemaphoreSubmitInfo::default()
            .semaphore(timeline)
            .value(value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
    };
    let waits: Vec<_> = places
        .iter()
        .map(|(place, timeline)| at(*timeline, place.before()))
        .collect();
    let signals: Vec<_> = places
        .iter()
        .map(|(place, timeline)| at(*timeline, place.after()))
        .collect();
    let done = submit(&waits, &signals)?;
    for (place, _) in places {
        place.take();
    }
    Ok(done)
}
