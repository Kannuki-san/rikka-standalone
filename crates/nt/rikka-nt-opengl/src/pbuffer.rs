use std::collections::HashMap;

use rikka_nt_kernel::subsystem::{User, set_last_error};
use rikka_sync::Mutex;

use crate::drawable;
use crate::egl::{display, token};
use crate::formats;
use crate::host::enter;
use crate::wgl::pairs;

pub(crate) const CREATE_WINDOW: &str = "CreateWindowExW";
pub(crate) const DESTROY_WINDOW: &str = "DestroyWindow";
pub(crate) const GET_DC: &str = "GetDC";
pub(crate) const RELEASE_DC: &str = "ReleaseDC";
pub(crate) const SET_FORMAT: &str = "wglSetPixelFormat";

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_DATA: u32 = 13;
const ERROR_NO_SYSTEM_RESOURCES: u32 = 1450;
pub(crate) const ERROR_INVALID_PIXEL_FORMAT: u32 = 2000;

static SIZES: Mutex<Option<HashMap<u64, [u32; 2]>>> = Mutex::new(None);

pub(crate) fn size(window: u64) -> Option<[u32; 2]> {
    SIZES.lock().as_ref()?.get(&window).copied()
}

pub(crate) fn limits(format: &formats::Format) -> [i32; 3] {
    let limit = |name| display().map_or(0, |display| display.attribute(format.configuration, name));
    [
        token::MAX_PBUFFER_WIDTH,
        token::MAX_PBUFFER_HEIGHT,
        token::MAX_PBUFFER_PIXELS,
    ]
    .map(limit)
}

fn refuse<T: Default>(error: u32) -> T {
    set_last_error(error);
    T::default()
}

fn open_window([width, height]: [i32; 2]) -> u64 {
    const CLASS: u64 = 0x8002;
    const IS_POPUP: u64 = 0x8000_0000;
    const IS_NOT_ACTIVATED: u64 = 0x0800_0000;
    let size = [width as u64, height as u64];
    let [width, height] = size;
    enter(
        CREATE_WINDOW,
        &[
            IS_NOT_ACTIVATED,
            CLASS,
            0,
            IS_POPUP,
            0,
            0,
            width,
            height,
            0,
            0,
            0,
            0,
        ],
    )
}

pub(crate) fn create(_dc: u64, number: i32, width: i32, height: i32, attributes: u64) -> u64 {
    const LARGEST: i32 = 0x2033;
    let Some(format) = formats::get(number) else {
        return refuse(ERROR_INVALID_PIXEL_FORMAT);
    };
    if width < 1 || height < 1 {
        return refuse(ERROR_INVALID_DATA);
    }
    let asked = unsafe { pairs::<i32>(attributes) };
    let shrinks = { asked.iter() }.any(|(name, value)| *name == LARGEST && *value != 0);
    let [widest, highest, _] = limits(format);
    if !shrinks && (width > widest || height > highest) {
        return refuse(ERROR_NO_SYSTEM_RESOURCES);
    }
    let size = [width.min(widest), height.min(highest)];
    let window = open_window(size);
    if window == 0 {
        return refuse(ERROR_NO_SYSTEM_RESOURCES);
    }
    let pixels = size.map(i32::unsigned_abs);
    SIZES.lock().get_or_insert_default().insert(window, pixels);
    let dc = enter(GET_DC, &[window]);
    let is_set = enter(SET_FORMAT, &[dc, number as u64, 0]) as u32 != 0;
    enter(RELEASE_DC, &[window, dc]);
    if is_set {
        return window;
    }
    destroy(window);
    refuse(ERROR_NO_SYSTEM_RESOURCES)
}

pub(crate) fn dc(pbuffer: u64) -> u64 {
    if size(pbuffer).is_none() {
        return refuse(ERROR_INVALID_HANDLE);
    }
    enter(GET_DC, &[pbuffer])
}

pub(crate) fn release_dc(pbuffer: u64, dc: u64) -> u32 {
    if size(pbuffer).is_none() {
        return refuse(ERROR_INVALID_HANDLE);
    }
    enter(RELEASE_DC, &[pbuffer, dc]) as u32
}

pub(crate) fn destroy(pbuffer: u64) -> bool {
    let mut sizes = SIZES.lock();
    let known = sizes.as_mut().and_then(|sizes| sizes.remove(&pbuffer));
    drop(sizes);
    if known.is_none() {
        return refuse(ERROR_INVALID_HANDLE);
    }
    drawable::forget(pbuffer);
    enter(DESTROY_WINDOW, &[pbuffer]) as u32 != 0
}

pub(crate) fn query(pbuffer: u64, name: i32, to: User<i32>) -> bool {
    const WIDTH: i32 = 0x2034;
    const HEIGHT: i32 = 0x2035;
    const IS_LOST: i32 = 0x2036;
    let Some([width, height]) = size(pbuffer) else {
        return refuse(ERROR_INVALID_HANDLE);
    };
    let value = match name {
        WIDTH => width as i32,
        HEIGHT => height as i32,
        IS_LOST => 0,
        _ => return refuse(ERROR_INVALID_DATA),
    };
    to.write(value).is_ok()
}
