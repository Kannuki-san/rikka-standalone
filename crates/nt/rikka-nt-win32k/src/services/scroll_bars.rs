use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, set_last_error};
use rikka_nt_measures::scroll::{Bar, mask};

use super::menus::refresh_frame;
use super::{session, window};
use crate::frame;
use crate::geometry::Rect;
use crate::messages::{send, send_structure};
use crate::session::Session;
use crate::windows::{
    EXTENDED_LEFT_SCROLL_BAR, STYLE_DISABLED, STYLE_HORIZONTAL_SCROLL, STYLE_VERTICAL_SCROLL,
    ScrollState, Window,
};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NO_SCROLLBARS: u32 = 1447;

const HORIZONTAL: u32 = 0;
const VERTICAL: u32 = 1;
const CONTROL: u32 = 2;
const BOTH: u32 = 3;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(super) struct ScrollInfo {
    len: u32,
    mask: u32,
    least: i32,
    most: i32,
    page: i32,
    position: i32,
    track: i32,
}

unsafe impl Plain for ScrollInfo {}

fn fail(error: u32) -> bool {
    set_last_error(error);
    false
}

fn style_of(bar: u32) -> u32 {
    match bar {
        HORIZONTAL => STYLE_HORIZONTAL_SCROLL,
        VERTICAL => STYLE_VERTICAL_SCROLL,
        BOTH => STYLE_HORIZONTAL_SCROLL | STYLE_VERTICAL_SCROLL,
        _ => 0,
    }
}

fn set_shown(session: &Session, handle: u32, style: u32, is_shown: bool) -> bool {
    let has_changed = {
        let mut windows = session.windows.lock();
        let Some(window) = windows.get_mut(handle) else {
            return false;
        };
        let before = window.style;
        if is_shown {
            window.style |= style;
        } else {
            window.style &= !style;
        }
        let has_changed = before != window.style;
        windows.publish(&session.desktop, handle);
        has_changed
    };
    if has_changed {
        refresh_frame(session, handle);
    }
    has_changed
}

pub(super) fn set(handle: u64, bar: u32, info: User<ScrollInfo>, redraws: bool) -> i32 {
    const SBM_SETSCROLLINFO: u32 = 0x00e9;
    let Some(session) = session() else {
        return 0;
    };
    let Some(handle) = window(session, handle) else {
        return 0;
    };
    let Ok(info) = info.read() else {
        fail(ERROR_INVALID_PARAMETER);
        return 0;
    };
    if bar == CONTROL {
        return send_structure(session, handle, SBM_SETSCROLLINFO, redraws.into(), info).0 as i32;
    }
    if bar > VERTICAL {
        fail(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let wanted = Bar {
        least: info.least,
        most: info.most,
        page: info.page,
        position: info.position,
    };
    let (after, is_idle, tells_disabled) = {
        let mut windows = session.windows.lock();
        let Some(window) = windows.get_mut(handle) else {
            return 0;
        };
        let state = &mut window.scroll_bars[bar as usize];
        state.bar = state.bar.changed(info.mask, wanted);
        let tells_disabled = info.mask & mask::DISABLES_IDLE != 0;
        let is_idle = state.bar.is_idle();
        if tells_disabled {
            state.disabled = if is_idle { ScrollState::BOTH_ARROWS } else { 0 };
        }
        (state.bar.position, is_idle, tells_disabled)
    };
    if info.mask & (mask::RANGE | mask::PAGE) != 0 && !tells_disabled {
        set_shown(session, handle, style_of(bar), !is_idle);
    }
    if redraws {
        crate::scroll::draw(session, handle);
    }
    after
}

pub(super) fn describe(
    handle: u64,
    _bar: u32,
    known: User<[i32; 4]>,
    to: User<ScrollInfo>,
) -> bool {
    let Some(session) = session() else {
        return false;
    };
    if window(session, handle).is_none() {
        return false;
    }
    let (Ok([least, most, page, position]), Ok(mut info)) = (known.read(), to.read()) else {
        return false;
    };
    if info.mask & mask::RANGE != 0 {
        (info.least, info.most) = (least, most);
    }
    if info.mask & mask::PAGE != 0 {
        info.page = page;
    }
    if info.mask & mask::POSITION != 0 {
        info.position = position;
    }
    if info.mask & mask::TRACK != 0 {
        info.track = position;
    }
    to.write(info).is_ok() && info.mask & mask::ALL != 0
}

pub(super) fn enable(handle: u64, bar: u32, arrows: u32) -> bool {
    const SBM_ENABLE_ARROWS: u32 = 0x00e4;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    if bar > BOTH || arrows > ScrollState::BOTH_ARROWS {
        return fail(ERROR_INVALID_PARAMETER);
    }
    if bar == CONTROL {
        return send(session, handle, SBM_ENABLE_ARROWS, arrows.into(), 0) != 0;
    }
    let has_changed = {
        let mut windows = session.windows.lock();
        let Some(window) = windows.get_mut(handle) else {
            return false;
        };
        let wanted = |index: u32| bar == BOTH || bar == index;
        let states = window.scroll_bars.iter_mut().zip([HORIZONTAL, VERTICAL]);
        let mut has_changed = false;
        for (state, _) in states.filter(|(_, index)| wanted(*index)) {
            has_changed |= std::mem::replace(&mut state.disabled, arrows) != arrows;
        }
        has_changed
    };
    if has_changed {
        crate::scroll::draw(session, handle);
    }
    has_changed
}

pub(super) fn show(handle: u64, bar: u32, is_shown: bool) -> bool {
    const HIDE: u32 = 0;
    const SHOW: u32 = 5;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    match bar {
        CONTROL => {
            crate::position::show(session, handle, if is_shown { SHOW } else { HIDE });
        }
        HORIZONTAL | VERTICAL | BOTH => {
            set_shown(session, handle, style_of(bar), is_shown);
        }
        _ => return fail(ERROR_INVALID_PARAMETER),
    }
    true
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(super) struct BarInfo {
    len: u32,
    area: Rect,
    arrow: i32,
    thumb: [i32; 2],
    reserved: u32,
    states: [u32; 6],
}

unsafe impl Plain for BarInfo {}

fn measure(window: &Window, is_vertical: bool) -> Option<BarInfo> {
    const BAR_SIZE: i32 = 17;
    const LEAST_THUMB: i32 = 8;
    const UNAVAILABLE: u32 = 0x0001;
    const INVISIBLE: u32 = 0x8000;
    const OFF_SCREEN: u32 = 0x0001_0000;
    let bar = if is_vertical { VERTICAL } else { HORIZONTAL };
    let state = &window.scroll_bars[bar as usize];
    let len = size_of::<BarInfo>() as u32;
    if window.style & style_of(bar) == 0 {
        let states = [INVISIBLE, 0, 0, 0, 0, 0];
        return Some(BarInfo {
            len,
            states,
            ..BarInfo::default()
        });
    }
    let size = window.dots.scale(BAR_SIZE);
    let client = window.client;
    let area = match (
        is_vertical,
        window.extended_style & EXTENDED_LEFT_SCROLL_BAR,
    ) {
        (true, 0) => Rect::new(client.right, client.top, client.right + size, client.bottom),
        (true, _) => Rect::new(client.left - size, client.top, client.left, client.bottom),
        (false, _) => Rect::new(
            client.left,
            client.bottom,
            client.right,
            client.bottom + size,
        ),
    };
    let room = if is_vertical {
        area.height()
    } else {
        area.width()
    };
    let arrow = size.min(room / 2);
    let least = window.dots.scale(LEAST_THUMB);
    let thumb = state.bar.thumb(room, arrow, least);
    let is_disabled = window.style & STYLE_DISABLED != 0;
    let part = |is_off: bool| {
        if is_off || is_disabled {
            UNAVAILABLE
        } else {
            0
        }
    };
    let is_there = |is_there: bool| if is_there { 0 } else { INVISIBLE };
    let (start, end) = thumb.unwrap_or((0, 0));
    let shown = frame::scroll_bars(window, window.rect)[usize::from(!is_vertical)];
    Some(BarInfo {
        len,
        area,
        arrow,
        thumb: [start, end],
        reserved: 0,
        states: [
            if shown {
                part(state.disabled == ScrollState::BOTH_ARROWS)
            } else {
                OFF_SCREEN
            },
            part(state.disabled & 1 != 0),
            is_there(start > arrow),
            is_there(thumb.is_some()),
            is_there(thumb.is_some() && end < room - arrow),
            part(state.disabled & 2 != 0),
        ],
    })
}

pub(super) fn information(handle: u64, object: i32, to: User<BarInfo>) -> bool {
    const SBM_GETSCROLLBARINFO: u32 = 0x00eb;
    const HORIZONTAL_BAR: i32 = -6;
    const VERTICAL_BAR: i32 = -5;
    const CLIENT: i32 = -4;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    let Ok(given) = to.read() else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    if given.len as usize != size_of::<BarInfo>() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let info = match object {
        CLIENT => {
            let answer = send_structure(session, handle, SBM_GETSCROLLBARINFO, 0, given);
            (answer.0 != 0).then_some(answer.1)
        }
        HORIZONTAL_BAR | VERTICAL_BAR => {
            let windows = session.windows.lock();
            let window = windows.get(handle);
            window.and_then(|window| measure(window, object == VERTICAL_BAR))
        }
        _ => return fail(ERROR_INVALID_PARAMETER),
    };
    match info {
        Some(info) => to.write(info).is_ok(),
        None => fail(ERROR_NO_SCROLLBARS),
    }
}
