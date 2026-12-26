use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::User;
use rikka_vector::Path;

use super::figures::enclosed;
use super::gdi;
use super::region::Complexity;
use super::shapes::{self, Ellipse};
use crate::geometry::{Point, Rect, Region};

const COMBINE_AND: u32 = 1;
const COMBINE_OR: u32 = 2;
const COMBINE_XOR: u32 = 3;
const COMBINE_DIFFERENCE: u32 = 4;
pub(super) const COMBINE_COPY: u32 = 5;

pub(crate) fn create_rect_region(left: i32, top: i32, right: i32, bottom: i32) -> u32 {
    let rect = Rect::new(left, top, right, bottom).normalized();
    gdi().map_or(0, |gdi| gdi.new_region(rect.into()))
}

fn new_region(outline: &Path) -> u32 {
    gdi().map_or(0, |gdi| gdi.new_region(enclosed(outline)))
}

pub(crate) fn create_elliptic_region(left: i32, top: i32, right: i32, bottom: i32) -> u32 {
    let bounds = Rect::new(left, top, right - 1, bottom - 1);
    new_region(
        &Ellipse::within(
            bounds.left.into(),
            bounds.top.into(),
            bounds.right.into(),
            bounds.bottom.into(),
        )
        .outline(),
    )
}

pub(crate) fn create_round_region(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    width: i32,
    height: i32,
) -> u32 {
    let bounds = Rect::new(left, top, right - 1, bottom - 1);
    new_region(&shapes::round_rect(bounds, width, height))
}

pub(crate) fn set_region(region: u32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    let Some(region) = gdi().and_then(|gdi| gdi.region(region)) else {
        return false;
    };
    region.set(Rect::new(left, top, right, bottom).normalized().into());
    true
}

pub(super) fn combined(first: Region, second: &Region, mode: u32) -> Option<Region> {
    let mut result = first;
    match mode {
        COMBINE_AND => result.intersect_region(second),
        COMBINE_OR => result.add_region(second),
        COMBINE_XOR => {
            let mut other = second.clone();
            other.subtract_region(&result);
            result.subtract_region(second);
            result.add_region(&other);
        }
        COMBINE_DIFFERENCE => result.subtract_region(second),
        COMBINE_COPY => {}
        _ => return None,
    }
    Some(result)
}

pub(crate) fn combine_regions(to: u32, first: u32, second: u32, mode: u32) -> i32 {
    let Some(gdi) = gdi() else {
        return Complexity::Error as i32;
    };
    let read = |handle: u32| gdi.region(handle).map(|region| region.get());
    let (Some(to), Some(first)) = (gdi.region(to), read(first)) else {
        return Complexity::Error as i32;
    };
    let second = if mode == COMBINE_COPY {
        Region::default()
    } else {
        match read(second) {
            Some(second) => second,
            None => return Complexity::Error as i32,
        }
    };
    let Some(result) = combined(first, &second, mode) else {
        return Complexity::Error as i32;
    };
    to.set(result) as i32
}

pub(crate) fn offset_region(region: u32, x: i32, y: i32) -> i32 {
    let Some(region) = gdi().and_then(|gdi| gdi.region(region)) else {
        return Complexity::Error as i32;
    };
    let mut moved = region.get();
    moved.offset(Point { x, y });
    region.set(moved) as i32
}

pub(crate) fn equal_regions(first: u32, second: u32) -> bool {
    let Some(gdi) = gdi() else {
        return false;
    };
    let (Some(first), Some(second)) = (gdi.region(first), gdi.region(second)) else {
        return false;
    };
    let (first, second) = (first.get(), second.get());
    let mut rest = first.clone();
    rest.subtract_region(&second);
    let mut other = second;
    other.subtract_region(&first);
    rest.is_empty() && other.is_empty()
}

pub(crate) fn region_box(region: u32, to: User<Rect>) -> i32 {
    let Some(region) = gdi().and_then(|gdi| gdi.region(region)) else {
        return Complexity::Error as i32;
    };
    let region = region.get();
    match to.write(region.bounds()) {
        Ok(()) => Complexity::from(&region) as i32,
        Err(_) => Complexity::Error as i32,
    }
}

pub(crate) fn point_in_region(region: u32, x: i32, y: i32) -> bool {
    gdi()
        .and_then(|gdi| gdi.region(region))
        .is_some_and(|region| region.get().contains(Point { x, y }))
}

pub(crate) fn rect_in_region(region: u32, rect: User<Rect>) -> bool {
    let (Some(region), Ok(rect)) = (gdi().and_then(|gdi| gdi.region(region)), rect.read()) else {
        return false;
    };
    let mut common = region.get();
    common.clip(&rect.normalized());
    !common.is_empty()
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct RegionHeader {
    len: u32,
    kind: u32,
    count: u32,
    rects_len: u32,
    bounds: Rect,
}

unsafe impl Plain for RegionHeader {}

pub(crate) fn region_data(region: u32, len: u32, to: User<u8>) -> u32 {
    let Some(region) = gdi().and_then(|gdi| gdi.region(region)) else {
        return 0;
    };
    let region = region.get();
    let mut parts = region.parts().to_vec();
    parts.sort_by_key(|part| (part.top, part.left));
    let rects_len = size_of_val(parts.as_slice());
    let total = (size_of::<RegionHeader>() + rects_len) as u32;
    if to.is_null() {
        return total;
    }
    if len < total {
        return 0;
    }
    let header = RegionHeader {
        len: size_of::<RegionHeader>() as u32,
        kind: 1,
        count: parts.len() as u32,
        rects_len: rects_len as u32,
        bounds: region.bounds(),
    };
    let written = to.cast().write(header).and_then(|()| {
        to.byte_offset(size_of::<RegionHeader>())
            .cast()
            .write_all(&parts)
    });
    if written.is_ok() { total } else { 0 }
}

pub(crate) fn create_region_from(_transform: u64, _len: u32, data: User<u8>) -> u32 {
    let Ok(header) = data.cast::<RegionHeader>().read() else {
        return 0;
    };
    let rects = data.byte_offset(header.len as usize).cast::<Rect>();
    let mut region = Region::default();
    for index in 0..header.count as usize {
        match rects.at(index).read() {
            Ok(rect) => region.add(rect),
            Err(_) => return 0,
        }
    }
    gdi().map_or(0, |gdi| gdi.new_region(region))
}
