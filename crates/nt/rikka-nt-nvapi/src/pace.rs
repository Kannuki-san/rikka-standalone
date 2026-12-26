use std::time::Duration;

use rikka_nt_graphics::latency::{self, Mode, REPORT_COUNT, Report, Step};
use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;

use crate::machine::gpus;
use crate::status::{Answer, Status};
use crate::structures::{
    AsideMarker, FrameReport, LatencyMarker, LatencyResult, Lent, SleepMode, SleepStatus,
};

static MODE: Mutex<Option<Mode>> = Mutex::new(None);

fn check(object: u64) -> Answer {
    gpus()?;
    if object == 0 {
        return Err(Status::InvalidArgument);
    }
    Ok(())
}

pub(crate) fn set_mode(device: u64, mode: User<SleepMode>) -> Answer {
    check(device)?;
    let asked = Lent::take(mode)?.value;
    let mode = Mode {
        has_low_latency: asked.has_low_latency != 0,
        interval: Duration::from_micros(asked.interval.into()),
    };
    *MODE.lock() = Some(mode);
    latency::set_mode(mode);
    Ok(())
}

pub(crate) fn status(device: u64, to: User<SleepStatus>) -> Answer {
    check(device)?;
    let mut lent = Lent::take(to)?;
    let mode = *MODE.lock();
    let (is_set, mode) = (mode.is_some(), mode.unwrap_or_default());
    lent.value = SleepStatus {
        word: lent.word(),
        has_low_latency: mode.has_low_latency.into(),
        has_variable_refresh: 0,
        has_forced_sync: 0,
        padding: 0,
        interval: mode.interval.as_micros() as u32,
        sleeps_itself: is_set.into(),
        flips_independently: 0,
        generated: 0,
        generates_dynamically: 0,
        target: 0,
        reserved: [0; 29],
    };
    lent.give_back()
}

pub(crate) fn sleep(device: u64) -> Answer {
    check(device)?;
    latency::sleep();
    Ok(())
}

fn step(kind: u32) -> Option<Step> {
    Some(match kind {
        0 => Step::SimulationStart,
        1 => Step::SimulationEnd,
        2 => Step::SubmissionStart,
        3 => Step::SubmissionEnd,
        4 => Step::PresentStart,
        5 => Step::PresentEnd,
        6 => Step::Input,
        _ => return None,
    })
}

pub(crate) fn mark(device: u64, marker: User<LatencyMarker>) -> Answer {
    check(device)?;
    let marker = Lent::take(marker)?.value;
    if let Some(step) = step(marker.kind) {
        latency::mark(marker.frame, step);
    }
    Ok(())
}

pub(crate) fn mark_aside(object: u64, marker: User<AsideMarker>) -> Answer {
    check(object)?;
    let marker = Lent::take(marker)?.value;
    tracing::trace!(marker.frame, marker.kind, marker.presented, "marker aside");
    Ok(())
}

pub(crate) fn set_aside(queue: u64, kind: u32) -> Answer {
    const MOST: u32 = 4;
    check(queue)?;
    if kind > MOST {
        return Err(Status::InvalidArgument);
    }
    tracing::debug!(kind, "queue aside");
    Ok(())
}

pub(crate) fn reports(device: u64, to: User<LatencyResult>) -> Answer {
    check(device)?;
    let mut lent = Lent::take(to)?;
    let known = latency::reports();
    lent.value.frames = [Report::default().into(); REPORT_COUNT];
    for (frame, report) in lent.value.frames.iter_mut().zip(known) {
        *frame = report.into();
    }
    lent.give_back()
}

impl From<Report> for FrameReport {
    fn from(report: Report) -> Self {
        let [start, end] = report.drawing;
        Self {
            frame: report.frame,
            input: report.input,
            simulation: report.simulation,
            submission: report.submission,
            presentation: report.presentation,
            driver: report.driver,
            queue: report.queue,
            drawing: report.drawing,
            active: (end - start) as u32,
            since_last: report.since_last,
            camera: 0,
            copy_between_cards: 0,
            generation: 0,
            reserved: [0; 26],
        }
    }
}
