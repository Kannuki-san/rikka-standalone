use std::collections::HashMap;

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;

use super::driver::Shared;
use crate::gdi::surface::{Format, Paint, RasterOperation, Surface};
use crate::geometry::{Point, Rect};

pub(super) mod format {
    pub(crate) const BITS_1: u32 = 1;
    pub(crate) const BITS_8: u32 = 3;
    pub(crate) const BITS_16: u32 = 4;
    pub(crate) const BITS_24: u32 = 5;
    pub(crate) const BITS_32: u32 = 6;
}

const IS_BITMAP: u16 = 0;
const IS_DEVICE: u16 = 1;
const IS_DEVICE_BITMAP: u16 = 3;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct SurfaceObject {
    pub(super) own: u64,
    pub(super) handle: u64,
    pub(super) device: u64,
    pub(super) number: u64,
    pub(super) size: Point,
    pub(super) len: u32,
    pub(super) padding: u32,
    pub(super) bits: u64,
    pub(super) first_row: u64,
    pub(super) stride: i32,
    pub(super) unique: u32,
    pub(super) format: u32,
    pub(super) kind: u16,
    pub(super) flags: u16,
}

unsafe impl Plain for SurfaceObject {}

fn pixels(number: u32) -> Option<Format> {
    const GREY: u32 = 0x01_0101;
    Some(match number {
        format::BITS_1 => Format::monochrome(),
        format::BITS_8 => Format::Indexed {
            bits: 8,
            colors: (0..=0xff).map(|level| level * GREY).collect(),
        },
        format::BITS_16 => Format::Rgb16 {
            has_wide_green: true,
        },
        format::BITS_24 => Format::Rgb24,
        format::BITS_32 => Format::Rgb32,
        _ => return None,
    })
}

impl SurfaceObject {
    pub(super) fn is_bitmap(&self) -> bool {
        self.kind == IS_BITMAP && self.first_row != 0
    }

    pub(super) fn over(bits: u64, size: Point, number: u32) -> Option<Self> {
        let stride = Surface::len_for(size.x, 1, &pixels(number)?);
        Some(Self {
            size,
            len: (stride * size.y as usize) as u32,
            bits,
            first_row: bits,
            stride: stride as i32,
            format: number,
            kind: IS_BITMAP,
            ..Self::default()
        })
    }

    pub(super) fn surface(&self) -> Option<Surface> {
        if !self.is_bitmap() {
            return None;
        }
        let is_bottom_up = self.stride < 0;
        let base = if is_bottom_up {
            self.bits
        } else {
            self.first_row
        };
        let (width, height) = (self.size.x, self.size.y);
        let format = pixels(self.format)?;
        let mut surface = Surface::over(base as usize, width, height, format, is_bottom_up);
        surface.stride = self.stride.unsigned_abs() as usize;
        Some(surface)
    }
}

#[derive(Debug)]
struct Made {
    object: Shared,
    _bits: Option<Shared>,
    is_banded: bool,
}

#[derive(Debug, Default)]
struct Objects {
    surfaces: HashMap<u64, Made>,
    palettes: HashMap<u64, bool>,
    clips: HashMap<u64, Shared>,
    last: u64,
}

static OBJECTS: Mutex<Option<Objects>> = Mutex::new(None);

fn with_objects<T>(use_them: impl FnOnce(&mut Objects) -> T) -> T {
    use_them(OBJECTS.lock().get_or_insert_default())
}

impl Objects {
    fn next(&mut self) -> u64 {
        const FIRST: u64 = 0x0185_0000;
        self.last += 1;
        FIRST + self.last
    }
}

fn insert(mut object: SurfaceObject, bits: Option<Shared>) -> u64 {
    let Some(memory) = Shared::new(size_of::<SurfaceObject>()) else {
        return 0;
    };
    with_objects(|objects| {
        let handle = objects.next();
        object.handle = handle;
        if memory.at(0).write(object).is_err() {
            return 0;
        }
        let made = Made {
            object: memory,
            _bits: bits,
            is_banded: false,
        };
        objects.surfaces.insert(handle, made);
        handle
    })
}

fn size_of_long(size: u64) -> Option<Point> {
    const MOST: i32 = 1 << 26;
    let size = Point {
        x: size as u32 as i32,
        y: (size >> 32) as u32 as i32,
    };
    let is_sensible = |side: i32| (1..=MOST).contains(&side);
    (is_sensible(size.x) && is_sensible(size.y)).then_some(size)
}

pub(crate) fn create_bitmap(
    size: u64,
    row_len: i32,
    number: u32,
    flags: u32,
    bits: u64,
    _more: u32,
) -> u64 {
    const IS_TOP_DOWN: u32 = 1;
    let Some((size, format)) = size_of_long(size).zip(pixels(number)) else {
        return 0;
    };
    let least = Surface::len_for(size.x, 1, &format) as i32;
    let stride = if row_len == 0 {
        least
    } else {
        row_len.saturating_abs()
    };
    if stride < least {
        return 0;
    }
    let len = stride as usize * size.y as usize;
    let own = if bits == 0 { Shared::new(len) } else { None };
    let bits = match &own {
        Some(own) => own.address() as u64,
        None if bits != 0 => bits,
        None => return 0,
    };
    let is_top_down = flags & IS_TOP_DOWN != 0;
    let last_row = bits + (len - stride as usize) as u64;
    let object = SurfaceObject {
        size,
        len: len as u32,
        bits,
        first_row: if is_top_down { bits } else { last_row },
        stride: if is_top_down { stride } else { -stride },
        format: number,
        kind: IS_BITMAP,
        ..SurfaceObject::default()
    };
    insert(object, own)
}

fn create_of_kind(own: u64, size: u64, number: u32, kind: u16) -> u64 {
    let Some(size) = size_of_long(size) else {
        return 0;
    };
    let object = SurfaceObject {
        own,
        size,
        format: number,
        kind,
        ..SurfaceObject::default()
    };
    insert(object, None)
}

pub(crate) fn create_device_surface(own: u64, size: u64, number: u32) -> u64 {
    create_of_kind(own, size, number, IS_DEVICE)
}

pub(crate) fn create_device_bitmap(own: u64, size: u64, number: u32) -> u64 {
    create_of_kind(own, size, number, IS_DEVICE_BITMAP)
}

pub(crate) fn delete_surface(handle: u64) -> bool {
    with_objects(|objects| objects.surfaces.remove(&handle)).is_some()
}

pub(crate) fn associate(handle: u64, device: u64, hooks: u32) -> bool {
    let Some(address) = super::device_address(device) else {
        return false;
    };
    let Some(at) = locked(handle) else {
        return false;
    };
    let Ok(mut object) = at.read() else {
        return false;
    };
    let own = User::<u64>::new(address + super::driver::OWN_DEVICE);
    object.device = own.read().unwrap_or_default();
    object.number = device;
    object.flags = hooks as u16;
    at.write(object).is_ok()
}

pub(super) fn addressed(handle: u64, device: u64) -> Option<User<SurfaceObject>> {
    let at = locked(handle)?;
    let mut object = at.read().ok()?;
    object.device = device;
    at.write(object).is_ok().then_some(at)
}

pub(super) fn locked(handle: u64) -> Option<User<SurfaceObject>> {
    with_objects(|objects| Some(objects.surfaces.get(&handle)?.object.at(0)))
}

pub(crate) fn lock(handle: u64) -> u64 {
    locked(handle).map_or(0, |object| object.address())
}

pub(crate) fn unlock(_object: u64) {}

pub(crate) fn mark_banded(handle: u64) -> bool {
    with_objects(|objects| {
        let surface = objects.surfaces.get_mut(&handle);
        surface.map(|surface| surface.is_banded = true).is_some()
    })
}

pub(super) fn is_banded(handle: u64) -> bool {
    with_objects(|objects| {
        let surface = objects.surfaces.get(&handle);
        surface.is_some_and(|surface| surface.is_banded)
    })
}

pub(crate) fn create_palette(
    mode: u32,
    _count: u32,
    _colors: u64,
    red: u32,
    _green: u32,
    _blue: u32,
) -> u64 {
    const HAS_MASKS: u32 = 2;
    const RED_FIRST: u32 = 4;
    let is_red_first = mode & RED_FIRST != 0 || mode & HAS_MASKS != 0 && red == 0xff;
    with_objects(|objects| {
        let handle = objects.next();
        objects.palettes.insert(handle, is_red_first);
        handle
    })
}

pub(crate) fn delete_palette(handle: u64) -> bool {
    with_objects(|objects| objects.palettes.remove(&handle)).is_some()
}

pub(super) fn is_red_first(palette: u64) -> bool {
    with_objects(|objects| objects.palettes.get(&palette).copied()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct ClipObject {
    unique: u32,
    bounds: Rect,
    complexity: [u8; 4],
}

unsafe impl Plain for ClipObject {}

pub(crate) fn create_clip() -> u64 {
    let Some(memory) = Shared::new(size_of::<ClipObject>()) else {
        return 0;
    };
    let address = memory.address() as u64;
    with_objects(|objects| objects.clips.insert(address, memory));
    address
}

pub(crate) fn delete_clip(clip: u64) {
    with_objects(|objects| objects.clips.remove(&clip));
}

fn clip_bounds(clip: u64) -> Option<Rect> {
    with_objects(|objects| Some(objects.clips.get(&clip)?.at::<ClipObject>(0)))?
        .read()
        .ok()
        .map(|clip| clip.bounds)
}

pub(crate) fn start_clip(clip: u64, _all: u32, _kind: u32, _order: u32, _limit: u32) -> i32 {
    const UNKNOWN: i32 = -1;
    if clip_bounds(clip).is_some() {
        1
    } else {
        UNKNOWN
    }
}

pub(crate) fn next_clip(clip: u64, len: u32, to: User<u32>) -> i32 {
    const FAILED: i32 = -1;
    const NO_MORE: i32 = 0;
    let Some(bounds) = clip_bounds(clip) else {
        return FAILED;
    };
    if (len as usize) < size_of::<u32>() + size_of::<Rect>() {
        return FAILED;
    }
    let told = to
        .write(1)
        .and_then(|()| to.byte_offset(size_of::<u32>()).cast().write(bounds));
    told.map_or(FAILED, |()| NO_MORE)
}

fn draw_on(object: User<SurfaceObject>, draw: impl FnOnce(&mut Surface) -> bool) -> bool {
    let surface = object.read().ok().and_then(|object| object.surface());
    surface.is_some_and(|mut surface| draw(&mut surface))
}

pub(crate) fn erase(object: User<SurfaceObject>, area: User<Rect>, index: u32) -> bool {
    let Ok(area) = area.read() else {
        return false;
    };
    draw_on(object, |surface| {
        let color = match &surface.format {
            Format::Indexed { colors, .. } => colors.get(index as usize).copied(),
            _ => Some(index),
        };
        let paint = Paint::Solid(color.unwrap_or_default());
        let whole = surface.bounds().into();
        surface.fill(&area, &whole, &paint, RasterOperation::PATTERN_COPY);
        true
    })
}

fn copy(
    to: User<SurfaceObject>,
    from: User<SurfaceObject>,
    clip: u64,
    target: Rect,
    source: Rect,
    operation: RasterOperation,
) -> bool {
    let Some(from) = from.read().ok().and_then(|object| object.surface()) else {
        return false;
    };
    let target = target.normalized();
    if target.is_empty() || source.is_empty() {
        return true;
    }
    draw_on(to, |surface| {
        let mut allowed = surface.bounds();
        if let Some(bounds) = clip_bounds(clip).filter(|bounds| !bounds.is_empty()) {
            allowed = allowed.intersection(&bounds);
        }
        let along = |at: i32, len: i32, source_len: i32| {
            (i64::from(at) * i64::from(source_len) / i64::from(len)) as i32
        };
        let bounds = from.bounds();
        surface.copy(&target, &allowed.into(), &Paint::None, operation, |x, y| {
            let at = Point {
                x: source.left + along(x - target.left, target.width(), source.width()),
                y: source.top + along(y - target.top, target.height(), source.height()),
            };
            bounds.contains(at).then(|| from.read(at.x, at.y))
        });
        true
    })
}

pub(crate) fn copy_bits(
    to: User<SurfaceObject>,
    from: User<SurfaceObject>,
    clip: u64,
    _colors: u64,
    target: User<Rect>,
    source: User<Point>,
) -> bool {
    let (Ok(target), Ok(source)) = (target.read(), source.read()) else {
        return false;
    };
    let source = Rect::from_size(source.x, source.y, target.width(), target.height());
    copy(
        to,
        from,
        clip,
        target,
        source,
        RasterOperation::from_code(0x00cc_0020),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bit_blt(
    to: User<SurfaceObject>,
    from: User<SurfaceObject>,
    mask: u64,
    clip: u64,
    _colors: u64,
    target: User<Rect>,
    source: User<Point>,
    _mask_at: User<Point>,
    brush: u64,
    _brush_at: User<Point>,
    operation: u32,
) -> bool {
    let Ok(target) = target.read() else {
        return false;
    };
    let operation = RasterOperation(operation as u8);
    if mask != 0 || brush != 0 || operation.uses_pattern() {
        return false;
    }
    if !operation.uses_source() {
        return draw_on(to, |surface| {
            let whole = surface.bounds().into();
            surface.fill(&target, &whole, &Paint::Solid(0), operation);
            true
        });
    }
    let Ok(source) = source.read() else {
        return false;
    };
    let source = Rect::from_size(source.x, source.y, target.width(), target.height());
    copy(to, from, clip, target, source, operation)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn stretch_blt(
    to: User<SurfaceObject>,
    from: User<SurfaceObject>,
    mask: u64,
    clip: u64,
    _colors: u64,
    _adjustment: u64,
    _halftone_at: User<Point>,
    target: User<Rect>,
    source: User<Rect>,
    _mask_at: User<Point>,
    _mode: u32,
) -> bool {
    let (Ok(target), Ok(source)) = (target.read(), source.read()) else {
        return false;
    };
    mask == 0
        && copy(
            to,
            from,
            clip,
            target,
            source.normalized(),
            RasterOperation::from_code(0x00cc_0020),
        )
}
