use rikka_nt_kernel::subsystem::call_user;

use crate::gdi::Target;
use crate::session::Session;
use crate::windows::{Area, STYLE_HORIZONTAL_SCROLL, STYLE_VERTICAL_SCROLL};

const CLIENT_PREPARE_SCROLL_BARS: u32 = 133;
const CLIENT_DRAW_SCROLL_BAR: u32 = 137;
const CLIENT_TRACK_SCROLL_BAR: u32 = 139;

pub(crate) const HIT_HORIZONTAL: u32 = 6;
pub(crate) const HIT_VERTICAL: u32 = 7;

fn call(number: u32, words: &[u64]) {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    if let Err(status) = call_user(number, bytes.len(), |_| bytes) {
        tracing::debug!(%status, number, "scroll bar call failed");
    }
}

pub(crate) fn prepare(session: &Session, handle: u32) {
    let has_bars = session.windows.lock().get(handle).is_some_and(|window| {
        window.style & (STYLE_HORIZONTAL_SCROLL | STYLE_VERTICAL_SCROLL) != 0
    });
    if has_bars {
        call(CLIENT_PREPARE_SCROLL_BARS, &[handle.into()]);
    }
}

pub(crate) fn draw(session: &Session, handle: u32) {
    let Some(style) = session
        .windows
        .lock()
        .get(handle)
        .map(|window| window.style)
    else {
        return;
    };
    let target = Target::Window {
        handle,
        area: Area::Window,
    };
    let Ok(dc) = session.gdi.create_dc(target, None) else {
        return;
    };
    for (is_vertical, bit) in [(0, STYLE_HORIZONTAL_SCROLL), (1, STYLE_VERTICAL_SCROLL)] {
        if style & bit != 0 {
            call(
                CLIENT_DRAW_SCROLL_BAR,
                &[handle.into(), dc.into(), is_vertical],
            );
        }
    }
    session.gdi.remove(dc);
}

pub(crate) fn track(_session: &Session, handle: u32, hit: u32, long: u64) {
    call(CLIENT_TRACK_SCROLL_BAR, &[handle.into(), long, hit.into()]);
}
