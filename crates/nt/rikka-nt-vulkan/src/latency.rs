use std::collections::BTreeMap;
use std::os::fd::{AsFd as _, OwnedFd};
use std::time::{Duration, Instant};

use rikka_nt_graphics::Pace;
use rikka_nt_kernel::subsystem::preferences;
use rikka_sync::Mutex;
use rikka_vulkan::vk;
use rustix::time::{ClockId, clock_gettime};

use crate::device::known;
use crate::fence_time::{finished_at, wait};
use crate::instance::result;
use crate::swapchain::find;

const MOST_REPORTS: usize = 64;

#[derive(Debug, Default)]
struct Mode {
    is_on: bool,
    interval: Duration,
    began: Option<Instant>,
}

#[derive(Debug, Default)]
struct Report {
    marks: [Option<Duration>; Self::MARKS],
    number: Option<u64>,
    handed_over: Duration,
    finished: Option<OwnedFd>,
}

impl Report {
    const MARKS: usize = 12;

    fn mark(&self, marker: vk::LatencyMarkerNV) -> Duration {
        let index = marker.as_raw() as usize;
        self.marks[index].unwrap_or_default()
    }

    fn finished_at(&self) -> Option<Duration> {
        finished_at(self.finished.as_ref()?.as_fd())
    }
}

#[derive(Debug, Default)]
pub(crate) struct Latency {
    mode: Mutex<Mode>,
    reports: Mutex<BTreeMap<u64, Report>>,
}

fn now() -> Duration {
    let now = clock_gettime(ClockId::Monotonic);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

impl Latency {
    fn change(&self, name: u64, change: impl FnOnce(&mut Report)) {
        let mut reports = self.reports.lock();
        change(reports.entry(name).or_default());
        while reports.len() > MOST_REPORTS {
            reports.pop_first();
        }
    }

    pub(crate) fn handed_over(&self, name: u64, number: u64, finished: Option<OwnedFd>) {
        self.change(name, |report| {
            report.number = Some(number);
            report.handed_over = now();
            report.finished = finished;
        });
    }

    fn wait_for_processor(&self) {
        const PATIENCE: Duration = Duration::from_millis(100);
        let before_last = {
            let reports = self.reports.lock();
            let mut handed_over = reports
                .values()
                .rev()
                .filter_map(|report| report.finished.as_ref());
            handed_over.nth(1).and_then(|fence| fence.try_clone().ok())
        };
        if let Some(fence) = before_last
            && let Err(error) = wait(fence.as_fd(), PATIENCE)
        {
            tracing::warn!("failed to wait for picture: {error}");
        }
    }

    fn wait_for_display(&self, pace: &Pace) {
        const LEAD: Duration = Duration::from_millis(4);
        const LOOKED_AT: usize = 8;
        let (last, work) = {
            let reports = self.reports.lock();
            let latest = reports.values().rev();
            let mut handed_over = latest.filter_map(|report| Some((report.number?, report)));
            let Some((last, _)) = handed_over.next() else {
                return;
            };
            let work = handed_over.take(LOOKED_AT).filter_map(|(_, report)| {
                let began = report.marks[vk::LatencyMarkerNV::SIMULATION_START.as_raw() as usize]?;
                report.finished_at()?.checked_sub(began)
            });
            (last, work.max())
        };
        let seen = |back: u64| pace.seen_at(last.checked_sub(back)?);
        let refresh = (1..=4).find_map(|back| seen(back)?.checked_sub(seen(back + 1)?));
        if let (Some(work), Some(refresh)) = (work, refresh)
            && work + LEAD < refresh
        {
            pace.wait_for(last);
        }
    }

    fn sleep(&self, pace: &Pace, waits_for_display: bool) {
        if self.mode.lock().is_on {
            self.wait_for_processor();
            if waits_for_display {
                self.wait_for_display(pace);
            }
        }
        let now = Instant::now();
        let begins = {
            let mut mode = self.mode.lock();
            let due = mode.began.map_or(now, |began| began + mode.interval);
            let begins = due.max(now);
            mode.began = Some(begins);
            begins
        };
        std::thread::sleep(begins - now);
    }

    fn timings(&self, pace: &Pace) -> Vec<Timing> {
        use vk::LatencyMarkerNV as Marker;
        let reports = self.reports.lock();
        let mut free = Duration::ZERO;
        let mut timings = Vec::new();
        for (name, report) in reports.iter() {
            let Some(finished) = report.finished_at() else {
                continue;
            };
            let submitted = report.mark(Marker::RENDERSUBMIT_START);
            let started = free.max(submitted);
            free = finished;
            let seen = report.number.and_then(|number| pace.seen_at(number));
            timings.push(Timing {
                name: *name,
                input: report.mark(Marker::INPUT_SAMPLE),
                simulation: [Marker::SIMULATION_START, Marker::SIMULATION_END]
                    .map(|marker| report.mark(marker)),
                submission: [submitted, report.mark(Marker::RENDERSUBMIT_END)],
                present: [
                    report.mark(Marker::PRESENT_START),
                    seen.unwrap_or_else(|| report.mark(Marker::PRESENT_END)),
                ],
                queue: [submitted, report.handed_over],
                processor: [started, finished],
            });
        }
        timings
    }
}

struct Timing {
    name: u64,
    input: Duration,
    simulation: [Duration; 2],
    submission: [Duration; 2],
    present: [Duration; 2],
    queue: [Duration; 2],
    processor: [Duration; 2],
}

impl Timing {
    fn write(&self, to: &mut vk::LatencyTimingsFrameReportNV<'_>) {
        let micros = |time: Duration| time.as_micros() as u64;
        to.present_id = self.name;
        to.input_sample_time_us = micros(self.input);
        [to.sim_start_time_us, to.sim_end_time_us] = self.simulation.map(micros);
        [to.render_submit_start_time_us, to.render_submit_end_time_us] =
            self.submission.map(micros);
        [to.present_start_time_us, to.present_end_time_us] = self.present.map(micros);
        [to.driver_start_time_us, to.driver_end_time_us] = self.queue.map(micros);
        [
            to.os_render_queue_start_time_us,
            to.os_render_queue_end_time_us,
        ] = [self.queue[0], self.processor[0]].map(micros);
        [to.gpu_render_start_time_us, to.gpu_render_end_time_us] = self.processor.map(micros);
    }
}

pub(crate) unsafe extern "C" fn set_mode(
    _device: vk::Device,
    swapchain: vk::SwapchainKHR,
    asked: *const vk::LatencySleepModeInfoNV<'_>,
) -> vk::Result {
    let Some(swapchain) = find(swapchain) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let asked = unsafe { asked.as_ref() };
    let mut mode = swapchain.latency.mode.lock();
    mode.is_on =
        preferences().has_reflex && asked.is_some_and(|asked| asked.low_latency_mode != vk::FALSE);
    let interval = asked.map_or(0, |asked| asked.minimum_interval_us);
    mode.interval = Duration::from_micros(interval.into());
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "C" fn sleep(
    device: vk::Device,
    swapchain: vk::SwapchainKHR,
    asked: *const vk::LatencySleepInfoNV<'_>,
) -> vk::Result {
    let (Some(device), Some(swapchain)) = (known(device), find(swapchain)) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let latency = &swapchain.latency;
    latency.sleep(swapchain.pace(), swapchain.waits_for_display());
    let asked = unsafe { &*asked };
    if asked.signal_semaphore.is_null() {
        return vk::Result::SUCCESS;
    }
    let signal = vk::SemaphoreSignalInfo::default()
        .semaphore(asked.signal_semaphore)
        .value(asked.value);
    result(unsafe { device.raw.signal_semaphore(&signal) })
}

pub(crate) unsafe extern "C" fn mark(
    _device: vk::Device,
    swapchain: vk::SwapchainKHR,
    asked: *const vk::SetLatencyMarkerInfoNV<'_>,
) {
    let Some(swapchain) = find(swapchain) else {
        return;
    };
    let asked = unsafe { &*asked };
    let index = asked.marker.as_raw() as usize;
    if index < Report::MARKS {
        let latency = &swapchain.latency;
        latency.change(asked.present_id, |report| report.marks[index] = Some(now()));
    }
}

pub(crate) unsafe extern "C" fn timings(
    _device: vk::Device,
    swapchain: vk::SwapchainKHR,
    to: *mut vk::GetLatencyMarkerInfoNV<'_>,
) {
    let to = unsafe { &mut *to };
    let timings = find(swapchain).map_or_else(Vec::new, |swapchain| {
        swapchain.latency.timings(swapchain.pace())
    });
    if to.p_timings.is_null() {
        to.timing_count = timings.len() as u32;
        return;
    }
    let given = timings.len().min(to.timing_count as usize);
    for (index, timing) in timings[timings.len() - given..].iter().enumerate() {
        timing.write(unsafe { &mut *to.p_timings.add(index) });
    }
    to.timing_count = given as u32;
}

pub(crate) unsafe extern "C" fn note_queue(
    _queue: vk::Queue,
    _asked: *const vk::OutOfBandQueueTypeInfoNV<'_>,
) {
}
