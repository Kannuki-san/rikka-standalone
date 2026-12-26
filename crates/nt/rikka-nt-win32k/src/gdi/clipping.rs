use rikka_nt_kernel::subsystem::User;

use super::dc::Target;
use super::region::Complexity;
use super::regions::{COMBINE_COPY, combined};
use super::{gdi, session};
use crate::geometry::{Point, Rect, Region};
use crate::session::Session;

pub(super) fn change_clip(dc: u32, change: impl FnOnce(Region) -> Option<Region>) -> i32 {
    let Some(session) = session() else {
        return Complexity::Error as i32;
    };
    let Some(dc) = session.gdi.dc(dc) else {
        return Complexity::Error as i32;
    };
    let mut dc = dc.lock();
    let present = match &dc.clip {
        Some(clip) => clip.clone(),
        None => session.gdi.device_bounds(session, &dc).into(),
    };
    match change(present) {
        Some(clip) => {
            let answer = Complexity::from(&clip) as i32;
            dc.clip = Some(clip);
            answer
        }
        None => Complexity::Error as i32,
    }
}

pub(crate) fn select_clip_region(dc: u32, region: u32, mode: u32) -> i32 {
    let Some(session) = session() else {
        return Complexity::Error as i32;
    };
    if region == 0 {
        let Some(dc) = session.gdi.dc(dc) else {
            return Complexity::Error as i32;
        };
        dc.lock().clip = None;
        return Complexity::Simple as i32;
    }
    let Some(region) = session.gdi.region(region) else {
        return Complexity::Error as i32;
    };
    let region = region.get();
    change_clip(dc, |present| {
        if mode == COMBINE_COPY {
            Some(region)
        } else {
            combined(present, &region, mode)
        }
    })
}

fn device_rect(dc: u32, rect: Rect) -> Option<Rect> {
    let attributes = gdi()?.attributes(dc)?;
    Some(attributes.rect_to_device(rect))
}

pub(crate) fn intersect_clip(dc: u32, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    let Some(rect) = device_rect(dc, Rect::new(left, top, right, bottom)) else {
        return Complexity::Error as i32;
    };
    change_clip(dc, |mut present| {
        present.clip(&rect);
        Some(present)
    })
}

pub(crate) fn exclude_clip(dc: u32, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    let Some(rect) = device_rect(dc, Rect::new(left, top, right, bottom)) else {
        return Complexity::Error as i32;
    };
    change_clip(dc, |mut present| {
        present.subtract(&rect);
        Some(present)
    })
}

pub(crate) fn offset_clip(dc: u32, x: i32, y: i32) -> i32 {
    change_clip(dc, |mut present| {
        present.offset(Point { x, y });
        Some(present)
    })
}

fn visible(session: &Session, dc: u32) -> Option<Region> {
    let found = session.gdi.dc(dc)?;
    if let Some(canvas) = session.gdi.canvas(session, dc) {
        let mut clip = canvas.clip;
        clip.offset(canvas.origin.negated());
        return Some(clip);
    }
    let found = found.lock();
    let bounds = session.gdi.device_bounds(session, &found);
    Some(found.clip.clone().unwrap_or_else(|| bounds.into()))
}

fn to_logical(dc: u32, rect: Rect) -> Rect {
    gdi()
        .and_then(|gdi| gdi.attributes(dc))
        .map_or(rect, |attributes| attributes.rect_to_logical(rect))
}

pub(crate) fn clip_box(dc: u32, to: User<Rect>) -> i32 {
    let Some(region) = session().and_then(|session| visible(session, dc)) else {
        return Complexity::Error as i32;
    };
    match to.write(to_logical(dc, region.bounds())) {
        Ok(()) => Complexity::from(&region) as i32,
        Err(_) => Complexity::Error as i32,
    }
}

pub(crate) fn random_region(dc: u32, region: u32, code: u32) -> i32 {
    const CLIP: u32 = 1;
    const SYSTEM: u32 = 4;
    let Some(session) = session() else {
        return -1;
    };
    let (Some(to), Some(found)) = (session.gdi.region(region), session.gdi.dc(dc)) else {
        return -1;
    };
    match code {
        CLIP => match &found.lock().clip {
            Some(clip) => {
                to.set(clip.clone());
                1
            }
            None => 0,
        },
        SYSTEM => {
            let Some(mut region) = visible(session, dc) else {
                return -1;
            };
            region.offset(origin_on_screen(session, dc));
            to.set(region);
            1
        }
        _ => 0,
    }
}

pub(super) fn origin_on_screen(session: &Session, dc: u32) -> Point {
    let Some(found) = session.gdi.dc(dc) else {
        return Point::default();
    };
    let target = found.lock().target;
    match target {
        Target::Window { handle, area } => {
            let windows = session.windows.lock();
            windows.get(handle).map_or(Point::default(), |window| {
                match area {
                    crate::windows::Area::Window => window.rect,
                    _ => window.client,
                }
                .origin()
            })
        }
        _ => Point::default(),
    }
}

pub(crate) fn is_point_visible(dc: u32, x: i32, y: i32) -> bool {
    session()
        .and_then(|session| visible(session, dc))
        .is_some_and(|region| region.contains(Point { x, y }))
}

pub(crate) fn is_rect_visible(dc: u32, rect: User<Rect>) -> bool {
    let Ok(rect) = rect.read() else {
        return false;
    };
    let Some(rect) = device_rect(dc, rect) else {
        return false;
    };
    session()
        .and_then(|session| visible(session, dc))
        .is_some_and(|mut region| {
            region.clip(&rect);
            !region.is_empty()
        })
}

pub(crate) fn set_meta_region(dc: u32) -> i32 {
    session()
        .and_then(|session| visible(session, dc))
        .map_or(Complexity::Error as i32, |region| {
            Complexity::from(&region) as i32
        })
}
