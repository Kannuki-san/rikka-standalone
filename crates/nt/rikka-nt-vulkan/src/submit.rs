use std::ffi::c_void;
use std::time::Duration;

use rikka_nt_graphics::Place;
use rikka_vulkan::vk;

use crate::chain::{Chain, chained};
use crate::device::{Device, of_queue};
use crate::fences::Signal;
use crate::memory::Ordered;

type Keys<'a> = vk::Win32KeyedMutexAcquireReleaseInfoKHR<'a>;
type Semaphore = vk::SemaphoreSubmitInfo<'static>;

#[derive(Default)]
struct Batch {
    waits: Vec<Semaphore>,
    commands: Vec<vk::CommandBuffer>,
    signals: Vec<Semaphore>,
    more: Chain,
}

fn at(semaphore: vk::Semaphore, value: u64) -> Semaphore {
    vk::SemaphoreSubmitInfo::default()
        .semaphore(semaphore)
        .value(value)
        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
}

unsafe fn list<'a, T>(count: u32, all: *const T) -> &'a [T] {
    if count == 0 || all.is_null() {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(all, count as usize) }
}

struct Values<'a> {
    waits: &'a [u64],
    signals: &'a [u64],
}

impl Batch {
    unsafe fn first(asked: &vk::SubmitInfo<'_>) -> Self {
        let next = asked.p_next;
        let values = unsafe {
            if let Some(given) = chained::<vk::TimelineSemaphoreSubmitInfo<'_>>(next) {
                Values {
                    waits: list(
                        given.wait_semaphore_value_count,
                        given.p_wait_semaphore_values,
                    ),
                    signals: list(
                        given.signal_semaphore_value_count,
                        given.p_signal_semaphore_values,
                    ),
                }
            } else if let Some(given) = chained::<vk::D3D12FenceSubmitInfoKHR<'_>>(next) {
                Values {
                    waits: list(
                        given.wait_semaphore_values_count,
                        given.p_wait_semaphore_values,
                    ),
                    signals: list(
                        given.signal_semaphore_values_count,
                        given.p_signal_semaphore_values,
                    ),
                }
            } else {
                Values {
                    waits: &[],
                    signals: &[],
                }
            }
        };
        let value = |values: &[u64], index: usize| values.get(index).copied().unwrap_or_default();
        let (waits, stages, commands, signals) = unsafe {
            (
                list(asked.wait_semaphore_count, asked.p_wait_semaphores),
                list(asked.wait_semaphore_count, asked.p_wait_dst_stage_mask),
                list(asked.command_buffer_count, asked.p_command_buffers),
                list(asked.signal_semaphore_count, asked.p_signal_semaphores),
            )
        };
        let mut more = unsafe { Chain::copy(next) };
        more.remove::<vk::TimelineSemaphoreSubmitInfo<'_>>();
        more.remove::<vk::D3D12FenceSubmitInfoKHR<'_>>();
        more.remove::<Keys<'_>>();
        Self {
            waits: waits
                .iter()
                .zip(stages)
                .enumerate()
                .map(|(index, (semaphore, stage))| {
                    let stages = vk::PipelineStageFlags2::from_raw(stage.as_raw().into());
                    at(*semaphore, value(values.waits, index)).stage_mask(stages)
                })
                .collect(),
            commands: commands.to_vec(),
            signals: signals
                .iter()
                .enumerate()
                .map(|(index, semaphore)| at(*semaphore, value(values.signals, index)))
                .collect(),
            more,
        }
    }

    unsafe fn second(asked: &vk::SubmitInfo2<'_>) -> Self {
        let plain = |given: &vk::SemaphoreSubmitInfo<'_>| {
            at(given.semaphore, given.value)
                .stage_mask(given.stage_mask)
                .device_index(given.device_index)
        };
        let mut more = unsafe { Chain::copy(asked.p_next) };
        more.remove::<Keys<'_>>();
        let (waits, commands, signals) = unsafe {
            (
                list(
                    asked.wait_semaphore_info_count,
                    asked.p_wait_semaphore_infos,
                ),
                list(
                    asked.command_buffer_info_count,
                    asked.p_command_buffer_infos,
                ),
                list(
                    asked.signal_semaphore_info_count,
                    asked.p_signal_semaphore_infos,
                ),
            )
        };
        Self {
            waits: waits.iter().map(plain).collect(),
            commands: commands.iter().map(|given| given.command_buffer).collect(),
            signals: signals.iter().map(plain).collect(),
            more,
        }
    }

    fn use_fences(&mut self, device: &Device, family: u32) -> Result<Vec<Signal>, vk::Result> {
        for wait in &mut self.waits {
            if let Some(timeline) = device.fences.timeline(wait.semaphore) {
                wait.semaphore = timeline;
            }
        }
        let mut given = Vec::new();
        for signal in &mut self.signals {
            if let Some(found) = device.fences.signal(signal.semaphore, signal.value) {
                signal.semaphore = found.timeline;
                let commands = device.fences.record(device, family, &found)?;
                self.commands.push(commands);
                given.push(found);
            }
        }
        Ok(given)
    }
}

#[derive(Clone, Copy)]
enum Way {
    First,
    Second,
}

unsafe fn hand_on(
    device: &Device,
    queue: vk::Queue,
    way: Way,
    batches: &mut [Batch],
    fence: vk::Fence,
) -> vk::Result {
    match way {
        Way::First => {
            struct Parts {
                waits: Vec<vk::Semaphore>,
                stages: Vec<vk::PipelineStageFlags>,
                before: Vec<u64>,
                signals: Vec<vk::Semaphore>,
                after: Vec<u64>,
            }
            let parts: Vec<_> = batches
                .iter()
                .map(|batch| Parts {
                    waits: batch.waits.iter().map(|wait| wait.semaphore).collect(),
                    stages: batch
                        .waits
                        .iter()
                        .map(|wait| {
                            vk::PipelineStageFlags::from_raw(wait.stage_mask.as_raw() as u32)
                        })
                        .collect(),
                    before: batch.waits.iter().map(|wait| wait.value).collect(),
                    signals: batch
                        .signals
                        .iter()
                        .map(|signal| signal.semaphore)
                        .collect(),
                    after: batch.signals.iter().map(|signal| signal.value).collect(),
                })
                .collect();
            for (batch, parts) in batches.iter_mut().zip(&parts) {
                batch.more.push(
                    vk::TimelineSemaphoreSubmitInfo::default()
                        .wait_semaphore_values(&parts.before)
                        .signal_semaphore_values(&parts.after),
                );
            }
            let all: Vec<_> = batches
                .iter_mut()
                .zip(&parts)
                .map(|(batch, parts)| {
                    let mut information = vk::SubmitInfo::default()
                        .wait_semaphores(&parts.waits)
                        .wait_dst_stage_mask(&parts.stages)
                        .signal_semaphores(&parts.signals);
                    information.command_buffer_count = batch.commands.len() as u32;
                    information.p_command_buffers = batch.commands.as_ptr();
                    information.p_next = batch.more.link();
                    information
                })
                .collect();
            let submit = device.replaced.commands().queue_submit;
            unsafe { submit(queue, all.len() as u32, all.as_ptr(), fence) }
        }
        Way::Second => {
            let commands: Vec<Vec<_>> = batches
                .iter()
                .map(|batch| {
                    let commands = batch.commands.iter();
                    commands
                        .map(|one| vk::CommandBufferSubmitInfo::default().command_buffer(*one))
                        .collect()
                })
                .collect();
            let all: Vec<_> = batches
                .iter_mut()
                .zip(&commands)
                .map(|(batch, commands)| {
                    let next = batch.more.link();
                    let mut information = vk::SubmitInfo2::default()
                        .wait_semaphore_infos(&batch.waits)
                        .command_buffer_infos(commands)
                        .signal_semaphore_infos(&batch.signals);
                    information.p_next = next;
                    information
                })
                .collect();
            let submit = device.raw.commands().queue_submit2;
            unsafe { submit(queue, all.len() as u32, all.as_ptr(), fence) }
        }
    }
}

#[derive(Default)]
struct Turns {
    used: Vec<Ordered>,
    left: Vec<(Ordered, u64)>,
}

impl Turns {
    unsafe fn take(device: &Device, next: *const c_void) -> Result<Self, vk::Result> {
        let mut turns = Self::default();
        let Some(keys) = (unsafe { chained::<Keys<'_>>(next) }) else {
            return Ok(turns);
        };
        let (acquired, acquired_keys, patiences, released, released_keys) = unsafe {
            (
                list(keys.acquire_count, keys.p_acquire_syncs),
                list(keys.acquire_count, keys.p_acquire_keys),
                list(keys.acquire_count, keys.p_acquire_timeouts),
                list(keys.release_count, keys.p_release_syncs),
                list(keys.release_count, keys.p_release_keys),
            )
        };
        for ((memory, key), patience) in acquired.iter().zip(acquired_keys).zip(patiences) {
            let Some(ordered) = device.memories.ordered(*memory) else {
                continue;
            };
            let patience =
                (*patience != u32::MAX).then(|| Duration::from_millis(u64::from(*patience)));
            let has_turn = ordered
                .0
                .turns()
                .is_none_or(|turns| turns.take(*key, patience));
            if !has_turn {
                return Err(vk::Result::TIMEOUT);
            }
            turns.used.push(ordered);
        }
        for (memory, key) in released.iter().zip(released_keys) {
            if let Some(ordered) = device.memories.ordered(*memory) {
                turns.used.push(ordered.clone());
                turns.left.push((ordered, *key));
            }
        }
        Ok(turns)
    }

    fn leave(self) {
        for ((shared, _), key) in self.left {
            if let Some(turns) = shared.turns() {
                turns.leave(key);
            }
        }
    }
}

unsafe fn submit_ordered(
    device: &Device,
    (queue, family): (vk::Queue, u32),
    way: Way,
    mut batches: Vec<Batch>,
    chains: &[*const c_void],
    fence: vk::Fence,
) -> Result<vk::Result, vk::Result> {
    let mut turns = Vec::new();
    for next in chains {
        turns.push(unsafe { Turns::take(device, *next)? });
    }
    let mut used: Vec<Ordered> = turns.iter().flat_map(|turns| turns.used.clone()).collect();
    if !device.fences.is_used() {
        used.extend(device.memories.unattended());
    }
    used.sort_by_key(|(shared, _)| shared.identity());
    used.dedup_by_key(|(shared, _)| shared.identity());
    let places: Vec<(Place<'_>, vk::Semaphore)> = used
        .iter()
        .filter_map(|(shared, timeline)| Some((shared.order()?.next(), *timeline)))
        .collect();
    let mut signals = Vec::new();
    if device.fences.is_used() {
        for batch in &mut batches {
            signals.extend(batch.use_fences(device, family)?);
        }
    }
    if let Some(first) = batches.first_mut() {
        let befores = places
            .iter()
            .map(|(place, timeline)| at(*timeline, place.before()));
        first.waits.extend(befores);
    }
    if let Some(last) = batches.last_mut() {
        let afters = places
            .iter()
            .map(|(place, timeline)| at(*timeline, place.after()));
        last.signals.extend(afters);
    }
    let done = unsafe { hand_on(device, queue, way, &mut batches, fence) };
    if done != vk::Result::SUCCESS {
        return Err(done);
    }
    for (place, _) in places {
        place.take();
    }
    for signal in &signals {
        device.fences.handed_over(signal);
    }
    turns.into_iter().for_each(Turns::leave);
    Ok(done)
}

fn is_alone(device: &Device) -> bool {
    !device.memories.are_ordered() && !device.fences.is_used()
}

pub(crate) unsafe extern "C" fn submit(
    queue: vk::Queue,
    count: u32,
    all: *const vk::SubmitInfo<'_>,
    fence: vk::Fence,
) -> vk::Result {
    let Some((device, family)) = of_queue(queue) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    if count == 0 || is_alone(&device) {
        return unsafe { (device.replaced.commands().queue_submit)(queue, count, all, fence) };
    }
    let all = unsafe { list(count, all) };
    let chains: Vec<_> = all.iter().map(|asked| asked.p_next).collect();
    let batches = all.iter().map(|asked| unsafe { Batch::first(asked) });
    let batches = batches.collect();
    let of = (queue, family);
    unsafe { submit_ordered(&device, of, Way::First, batches, &chains, fence) }
        .unwrap_or_else(|error| error)
}

pub(crate) unsafe extern "C" fn submit_more(
    queue: vk::Queue,
    count: u32,
    all: *const vk::SubmitInfo2<'_>,
    fence: vk::Fence,
) -> vk::Result {
    let Some((device, family)) = of_queue(queue) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    if count == 0 || is_alone(&device) {
        return unsafe { (device.raw.commands().queue_submit2)(queue, count, all, fence) };
    }
    let all = unsafe { list(count, all) };
    let chains: Vec<_> = all.iter().map(|asked| asked.p_next).collect();
    let batches = all.iter().map(|asked| unsafe { Batch::second(asked) });
    let batches = batches.collect();
    let of = (queue, family);
    unsafe { submit_ordered(&device, of, Way::Second, batches, &chains, fence) }
        .unwrap_or_else(|error| error)
}
