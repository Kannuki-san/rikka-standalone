use std::ffi::CStr;

use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{DriverFunction, Width, set_last_error};

use crate::context::{self, Wish, current, number_of, reading_from, with_wish};
use crate::egl::token;
use crate::formats::{self, Described, Format, attribute};
use crate::host::{CREATE_CONTEXT, MAKE_CURRENT, enter};
use crate::narrow::text_at;
use crate::pbuffer::{self, ERROR_INVALID_PIXEL_FORMAT};

const EXTENSIONS: &CStr = c"WGL_ARB_context_flush_control WGL_ARB_create_context \
WGL_ARB_create_context_no_error WGL_ARB_create_context_profile \
WGL_ARB_create_context_robustness WGL_ARB_extensions_string \
WGL_ARB_framebuffer_sRGB WGL_ARB_make_current_read WGL_ARB_multisample WGL_ARB_pbuffer \
WGL_ARB_pixel_format WGL_ARB_pixel_format_float WGL_EXT_create_context_es2_profile \
WGL_EXT_create_context_es_profile WGL_EXT_extensions_string WGL_EXT_framebuffer_sRGB \
WGL_EXT_swap_control WGL_EXT_swap_control_tear";

const ERROR_INVALID_DATA: u32 = 13;
const ERROR_INVALID_VERSION: u32 = 0x2095;

pub(crate) fn commands() -> Vec<DriverFunction> {
    let commands = function_table! {
        wglGetExtensionsStringARB => extensions_of,
        wglGetExtensionsStringEXT => extensions,
        wglCreateContextAttribsARB => create_context,
        wglMakeContextCurrentARB => make_current,
        wglGetCurrentReadDCARB => current_source,
        wglChoosePixelFormatARB => choose_format,
        wglChoosePixelFormatEXT => choose_format,
        wglGetPixelFormatAttribivARB => integers,
        wglGetPixelFormatAttribivEXT => integers,
        wglGetPixelFormatAttribfvARB => reals,
        wglGetPixelFormatAttribfvEXT => reals,
        wglCreatePbufferARB => pbuffer::create,
        wglGetPbufferDCARB => pbuffer::dc,
        wglReleasePbufferDCARB => pbuffer::release_dc,
        wglDestroyPbufferARB => pbuffer::destroy,
        wglQueryPbufferARB => pbuffer::query,
        wglSwapIntervalEXT => set_interval,
        wglGetSwapIntervalEXT => interval,
    };
    commands.to_vec()
}

fn extensions_of(_dc: u64) -> u64 {
    extensions()
}

fn extensions() -> u64 {
    match Width::of_process() {
        Width::Wide => EXTENSIONS.as_ptr() as u64,
        Width::Narrow => text_at(EXTENSIONS),
    }
}

pub(crate) unsafe fn pairs<T: Copy + PartialEq + Default>(list: u64) -> Vec<(T, T)> {
    let list = list as *const T;
    if list.is_null() {
        return Vec::new();
    }
    (0..)
        .map(|index| unsafe { list.add(2 * index).read() })
        .take_while(|name| *name != T::default())
        .enumerate()
        .map(|(index, name)| (name, unsafe { list.add(2 * index + 1).read() }))
        .collect()
}

fn wish_for(shared: u64, asked: &[(i32, i32)]) -> Option<Wish> {
    const MAJOR: i32 = 0x2091;
    const MINOR: i32 = 0x2092;
    const LAYER: i32 = 0x2093;
    const FLAGS: i32 = 0x2094;
    const PROFILE: i32 = 0x9126;
    const RESET: i32 = 0x8256;
    const FLUSH: i32 = 0x2097;
    const NO_ERROR: i32 = 0x31b3;
    const ES_PROFILE: i32 = 4;
    const ROBUST: i32 = 4;
    const EGL_ROBUST: i32 = 0x30b2;
    const EGL_NO_ERROR: i32 = 0x31b3;
    const TRUE: i32 = 1;
    let mut wish = Wish {
        shared,
        ..Wish::default()
    };
    let is_es = asked
        .iter()
        .any(|&(name, value)| name == PROFILE && value & ES_PROFILE != 0);
    if is_es {
        wish.api = token::OPENGL_ES_API;
    }
    for &(name, value) in asked {
        let attribute = match name {
            MAJOR => (token::CONTEXT_MAJOR, value),
            MINOR => (token::CONTEXT_MINOR, value),
            FLAGS => {
                if value & ROBUST != 0 {
                    wish.attributes.extend([EGL_ROBUST, TRUE]);
                }
                if is_es {
                    continue;
                }
                (token::CONTEXT_FLAGS, value & !ROBUST)
            }
            PROFILE if is_es => continue,
            PROFILE => (token::CONTEXT_PROFILE, value),
            RESET => (token::CONTEXT_RESET, reset_of(value)),
            NO_ERROR => (EGL_NO_ERROR, value),
            LAYER | FLUSH => continue,
            name => {
                tracing::debug!("unknown attribute of context: {name:#x} = {value:#x}");
                return None;
            }
        };
        wish.attributes.extend([attribute.0, attribute.1]);
    }
    Some(wish)
}

fn reset_of(value: i32) -> i32 {
    const LOSES: i32 = 0x8252;
    const EGL_LOSES: i32 = 0x31bf;
    const EGL_SAYS_NOTHING: i32 = 0x31be;
    if value == LOSES {
        EGL_LOSES
    } else {
        EGL_SAYS_NOTHING
    }
}

fn create_context(dc: u64, shared: u64, attributes: u64) -> u64 {
    let Some(shared) = number_of(shared) else {
        set_last_error(ERROR_INVALID_DATA);
        return 0;
    };
    let asked = unsafe { pairs::<i32>(attributes) };
    let Some(wish) = wish_for(shared, &asked) else {
        set_last_error(ERROR_INVALID_DATA);
        return 0;
    };
    let context = with_wish(wish, || enter(CREATE_CONTEXT, &[dc]));
    if context == 0 {
        set_last_error(ERROR_INVALID_VERSION);
    }
    context
}

fn make_current(draw: u64, read: u64, context: u64) -> bool {
    reading_from(read, || enter(MAKE_CURRENT, &[draw, context])) as u32 != 0
}

fn current_source() -> u64 {
    context::source()
}

fn set_interval(interval: i32) -> bool {
    match current() {
        Some(current) => {
            current.draw.set_interval(interval);
            true
        }
        None => false,
    }
}

fn interval() -> i32 {
    current().map_or(0, |current| current.draw.interval())
}

fn suits(format: &Described, name: i32, wanted: i32) -> bool {
    let is_least = matches!(
        name,
        attribute::COLOR_BITS
            | attribute::RED_BITS
            | attribute::GREEN_BITS
            | attribute::BLUE_BITS
            | attribute::ALPHA_BITS
            | attribute::ACCUMULATION_BITS..=attribute::AUXILIARY
            | attribute::TO_PBUFFER..=attribute::PBUFFER_HEIGHT
            | attribute::SAMPLE_BUFFERS
            | attribute::SAMPLES
    );
    let is_double = format.attribute(attribute::DOUBLE) == Some(1);
    match format.attribute(name) {
        Some(value) if is_least => value >= wanted,
        Some(value) if name == attribute::SWAP_METHOD => value == wanted || is_double,
        Some(value) => value == wanted,
        None => wanted == 0,
    }
}

fn excess(format: &Format, wanted: &[(i32, i32)]) -> (i32, i32, i32) {
    let asked = |name: i32| {
        let found = wanted.iter().find(|(known, _)| *known == name);
        found.map_or(0, |(_, value)| *value)
    };
    (
        format.samples - asked(attribute::SAMPLES),
        (format.color_bits() - asked(attribute::COLOR_BITS)).max(0),
        (format.depth - asked(attribute::DEPTH_BITS)).max(0),
    )
}

fn choose_format(_dc: u64, integers: u64, reals: u64, limit: u32, to: u64, count: u64) -> bool {
    let mut wanted = unsafe { pairs::<i32>(integers) };
    let reals = unsafe { pairs::<f32>(reals) };
    wanted.extend(
        reals
            .into_iter()
            .map(|(name, value)| (name as i32, value as i32)),
    );
    let all = formats::all().iter().enumerate();
    let mut found: Vec<_> = all
        .filter(|(_, format)| {
            let described = Described::from(*format);
            wanted
                .iter()
                .all(|(name, value)| suits(&described, *name, *value))
        })
        .collect();
    found.sort_by_key(|(_, format)| excess(format, &wanted));
    found.truncate(limit as usize);
    for (place, (index, _)) in found.iter().enumerate() {
        unsafe { (to as *mut i32).add(place).write(*index as i32 + 1) };
    }
    unsafe { *(count as *mut u32) = found.len() as u32 };
    true
}

fn answer_all(
    dc: u64,
    number: i32,
    count: u32,
    names: u64,
    mut give: impl FnMut(usize, i32),
) -> bool {
    let format = Described::find(dc, number);
    for index in 0..count as usize {
        let name = unsafe { (names as *const i32).add(index).read() };
        if name == attribute::FORMAT_COUNT {
            give(index, formats::count(dc));
            continue;
        }
        let Some(format) = &format else {
            set_last_error(ERROR_INVALID_PIXEL_FORMAT);
            return false;
        };
        let Some(value) = format.attribute(name) else {
            tracing::debug!("unknown attribute of pixel format: {name:#x}");
            set_last_error(ERROR_INVALID_DATA);
            return false;
        };
        give(index, value);
    }
    true
}

fn integers(dc: u64, number: i32, _layer: i32, count: u32, names: u64, to: u64) -> bool {
    answer_all(dc, number, count, names, |index, value| unsafe {
        (to as *mut i32).add(index).write(value);
    })
}

fn reals(dc: u64, number: i32, _layer: i32, count: u32, names: u64, to: u64) -> bool {
    answer_all(dc, number, count, names, |index, value| unsafe {
        (to as *mut f32).add(index).write(value as f32);
    })
}
