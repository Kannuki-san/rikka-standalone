use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_kernel::subsystem::{User, process_id, set_last_error};
use rikka_sync::Mutex;

use super::{session, window};
use crate::metrics::{Dots, METRIC_COUNT, RESOLUTION_METRICS, system_metrics};

const ERROR_INVALID_PARAMETER: u32 = 87;

fn fail(error: u32) -> bool {
    set_last_error(error);
    false
}

static ORIENTATIONS: AtomicU32 = AtomicU32::new(0);

pub(super) fn orientations(to: User<u32>) -> bool {
    to.write(ORIENTATIONS.load(Ordering::Relaxed)).is_ok() || fail(ERROR_INVALID_PARAMETER)
}

pub(super) fn set_orientations(wanted: u32) -> bool {
    const ALL: u32 = 0x0f;
    if wanted & !ALL != 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    ORIENTATIONS.store(wanted, Ordering::Relaxed);
    true
}

pub(super) fn orientations_of(process: u32, to: User<u32>, is_set: User<u32>) -> bool {
    let own = if process == process_id() {
        ORIENTATIONS.load(Ordering::Relaxed)
    } else {
        0
    };
    let is_told = to.write(own).is_ok() && is_set.write((own != 0).into()).is_ok();
    is_told || fail(ERROR_INVALID_PARAMETER)
}

static WHEEL_ROUTING: AtomicU32 = AtomicU32::new(0);

pub(super) fn route_wheel(mode: u32) -> bool {
    const MOST: u32 = 2;
    if mode > MOST {
        return fail(ERROR_INVALID_PARAMETER);
    }
    WHEEL_ROUTING.store(mode, Ordering::Relaxed);
    true
}

static FEEDBACK: Mutex<Option<HashMap<(u32, u32), u32>>> = Mutex::new(None);

const FEEDBACK_KINDS: std::ops::RangeInclusive<u32> = 1..=11;

pub(super) fn set_feedback(
    handle: u64,
    kind: u32,
    flags: u32,
    len: u32,
    setting: User<u32>,
) -> bool {
    const WORD_LEN: u32 = 4;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    let is_reset = len == 0 && setting.address() == 0;
    if !FEEDBACK_KINDS.contains(&kind) || flags != 0 || !(is_reset || len == WORD_LEN) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut feedback = FEEDBACK.lock();
    let feedback = feedback.get_or_insert_default();
    if is_reset {
        feedback.remove(&(handle, kind));
        return true;
    }
    match setting.read() {
        Ok(setting) => {
            feedback.insert((handle, kind), (setting != 0).into());
            true
        }
        Err(_) => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn feedback(handle: u64, kind: u32, flags: u32, len: User<u32>, to: User<u32>) -> bool {
    const INCLUDES_ANCESTORS: u32 = 1;
    const WORD_LEN: u32 = 4;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    if !FEEDBACK_KINDS.contains(&kind) || flags & !INCLUDES_ANCESTORS != 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut around = vec![handle];
    if flags & INCLUDES_ANCESTORS != 0 {
        let windows = session.windows.lock();
        let mut at = windows.get(handle);
        while let Some(parent) = at.and_then(|window| windows.get(window.parent)) {
            around.push(parent.handle);
            at = Some(parent);
        }
    }
    let known = {
        let feedback = FEEDBACK.lock();
        let feedback = feedback.as_ref();
        around
            .iter()
            .find_map(|window| feedback?.get(&(*window, kind)).copied())
    };
    let Some(known) = known else {
        return false;
    };
    if len.write(WORD_LEN).is_err() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    to.address() == 0 || to.write(known).is_ok()
}

pub(super) fn metric_for(index: u32, dots: u32) -> i32 {
    let index = index as usize;
    let Some(session) = session().filter(|_| index < METRIC_COUNT) else {
        return 0;
    };
    let value = system_metrics(session.display.screen())[index];
    if RESOLUTION_METRICS.contains(&index) {
        Dots(dots as u16).metric(index, value)
    } else {
        value
    }
}

fn is_resolution(dots: u32) -> bool {
    (96..=480).contains(&dots)
}

pub(super) fn ensure_resolution(dots: u32) -> bool {
    is_resolution(dots)
}

pub(super) fn set_resolution(handle: u64, dots: u32) -> bool {
    let is_known = session().is_some_and(|session| window(session, handle).is_some());
    is_known && (is_resolution(dots) || fail(ERROR_INVALID_PARAMETER))
}
