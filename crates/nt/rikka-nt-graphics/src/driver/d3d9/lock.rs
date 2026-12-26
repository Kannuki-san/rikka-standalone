use std::sync::atomic::Ordering;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;

use super::device::{DeviceState, Owner, answer};
use super::formats::LegacyFormat;
use super::handle::find;
use super::result;
use super::surface::Surface;
use crate::driver::fields::{Fields, write_pointer};
use crate::driver::immediate::bound::Dirty;
use crate::driver::immediate::copy::Area;
use crate::driver::immediate::resource::{Contained, Resource, Texture};
use crate::driver::immediate::storage::{Place, Storage};
use crate::gpu::Error;

const STILL_DRAWING: u32 = 0x8876_021c;

#[derive(Clone, Copy, Debug)]
struct How(u32);

impl How {
    const READ_ONLY: u32 = 1 << 0;
    const NO_OVERWRITE: u32 = 1 << 2;
    const DISCARD: u32 = 1 << 3;
    const HAS_RANGE: u32 = 1 << 4;
    const HAS_AREA: u32 = 1 << 5;
    const HAS_BOX: u32 = 1 << 6;
    const ONLY_TELLS: u32 = 1 << 7;
    const DOES_NOT_WAIT: u32 = 1 << 9;

    const fn has(self, flag: u32) -> bool {
        self.0 & flag != 0
    }
}

#[derive(Debug)]
pub(super) struct Lock {
    surface: &'static Surface,
    part: u32,
    area: Option<Area>,
    place: &'static Place,
    is_written: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Found {
    data: u64,
    row_len: u32,
    slice_len: u32,
}

struct Request {
    surface: &'static Surface,
    part: u32,
    region: [u32; 6],
    answer_at: u64,
    how: How,
}

impl Request {
    fn read(request: u64) -> Result<Self, NtStatus> {
        let mut asked = Fields::new(request);
        let resource = asked.pointer()?;
        let part = asked.word()?;
        let region = asked.words()?;
        let answer_at = asked.skip_pointer();
        let [_, _, how] = asked.words()?;
        Ok(Self {
            surface: find(resource).ok_or(NtStatus::INVALID_HANDLE)?,
            part,
            region,
            answer_at,
            how: How(how),
        })
    }

    fn area(&self) -> Option<Area> {
        let [left, top, right, bottom, front, back] = self.region.map(|side| side as i32);
        if self.how.has(How::HAS_BOX) {
            Some(Area {
                left,
                top,
                front,
                right,
                bottom,
                back,
            })
        } else {
            self.how.has(How::HAS_AREA).then_some(Area {
                left,
                top,
                front: 0,
                right,
                bottom,
                back: 1,
            })
        }
    }

    fn tell(&self, found: Found) -> Result<(), NtStatus> {
        write_pointer(self.answer_at, found.data)?;
        let mut after = Fields::new(self.answer_at);
        after.skip_pointer();
        User::new(after.place()).write_all(&[found.row_len, found.slice_len])
    }
}

fn found_in(texture: &Texture, part: u32, area: Option<Area>, data: u64) -> Found {
    let at = texture.placement(part);
    let format = &texture.format;
    let corner = area.map_or([0; 3], |area| {
        [area.left, area.top, area.front].map(|side| side.max(0) as u32)
    });
    let [x, y, z] = corner;
    let into = u64::from(z) * u64::from(at.slice_len)
        + u64::from(y / format.block) * u64::from(at.row_len)
        + u64::from(x / format.block * format.len);
    Found {
        data: data + at.offset + into,
        row_len: at.row_len,
        slice_len: at.slice_len,
    }
}

impl DeviceState {
    pub(super) fn finish_reads(&self, surface: &Surface) {
        self.recorder.finish(surface.read.load(Ordering::Relaxed));
    }

    pub(super) fn renew_buffer(
        &self,
        resource: &'static Resource,
        storage: &'static Storage,
    ) -> Result<&'static Place, Error> {
        storage.renew(self.device, &self.recorder.releases, |place| {
            self.post_move(resource, storage, place)
        })
    }

    fn post_move(
        &self,
        resource: &'static Resource,
        storage: &'static Storage,
        place: &'static Place,
    ) -> u64 {
        self.recorder.post_near(place.hint(), move |pipeline| {
            storage.move_to(place);
            pipeline.context.dirty |= Dirty::users_of(resource);
            Ok(())
        })
    }

    fn settle(&self, resource: &Resource, waits: bool) -> Result<bool, Error> {
        let mut pipeline = self.recorder.settled();
        pipeline.context.settle(resource, waits)
    }

    fn lock_buffer(
        &self,
        resource: &'static Resource,
        storage: &'static Storage,
        request: &Request,
    ) -> Result<Option<Found>, Error> {
        let how = request.how;
        let place = if how.has(How::DISCARD) {
            self.renew_buffer(resource, storage)?
        } else if how.has(How::NO_OVERWRITE) {
            storage.latest()
        } else {
            let waits = !how.has(How::DOES_NOT_WAIT);
            if !self.settle(resource, waits)? {
                return Ok(None);
            }
            storage.latest()
        };
        let offset = if how.has(How::HAS_RANGE) {
            request.region[0]
        } else {
            0
        };
        Ok(Some(Found {
            data: place.mapped().ok_or(Error::NoGpu)? + u64::from(offset),
            row_len: resource.len as u32,
            slice_len: resource.len as u32,
        }))
    }

    fn renew_linear(
        &self,
        surface: &'static Surface,
        storage: &'static Storage,
        keeps: bool,
    ) -> Result<&'static Place, Error> {
        let before = storage.latest();
        let releases = &self.recorder.releases;
        let place = storage.renew(self.device, releases, |place| {
            self.post(move |_| {
                storage.move_to(place);
                Ok(())
            })
        })?;
        if let (true, Some(from), Some(to), Some(texture)) =
            (keeps, before.mapped(), place.mapped(), surface.texture())
        {
            let len = texture.linear_len() as usize;
            unsafe { std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, len) };
        }
        Ok(place)
    }

    fn lock_texture(
        &self,
        surface: &'static Surface,
        texture: &'static Texture,
        request: &Request,
    ) -> Result<Option<Found>, Error> {
        let how = request.how;
        let storage = surface.linear(self.device).ok_or(Error::NoGpu)?;
        let part = surface.subresource(request.part);
        let area = request.area().map(|area| texture.stored(area));
        let is_written = !how.has(How::READ_ONLY);
        let discards = how.has(How::DISCARD) && is_written;
        if surface.is_ahead() && !discards && !self.catch_up(surface, storage)? {
            return Ok(None);
        }
        let is_read = || {
            let last = surface.uploaded.load(Ordering::Relaxed);
            !self.recorder.releases.is_released(last)
        };
        let place = if discards || is_written && is_read() {
            self.renew_linear(surface, storage, !discards)?
        } else {
            storage.latest()
        };
        let data = place.mapped().ok_or(Error::NoGpu)?;
        self.locks.lock().push(Lock {
            surface,
            part,
            area,
            place,
            is_written,
        });
        let mut found = found_in(texture, part, area, data);
        if surface.format.is_some_and(LegacyFormat::is_disguised) {
            let extent = surface.level_extent(part % surface.level_count());
            (found.row_len, found.slice_len) = LegacyFormat::told_lens(extent.width, extent.height);
        }
        Ok(Some(found))
    }

    fn catch_up(
        &self,
        surface: &'static Surface,
        storage: &'static Storage,
    ) -> Result<bool, Error> {
        let (Some(resource), Some(texture)) = (surface.resource, surface.texture()) else {
            return Ok(true);
        };
        let place = storage.latest();
        self.post(move |pipeline| {
            for part in 0..texture.level_count * texture.layer_count {
                pipeline
                    .context
                    .download_linear(resource, part, None, place)?;
            }
            Ok(())
        });
        self.settle(resource, true)?;
        surface.catch_up();
        Ok(true)
    }

    fn unlock(&self, lock: Lock) {
        let Lock {
            surface,
            part,
            area,
            place,
            is_written,
        } = lock;
        let Some(resource) = surface.resource.filter(|_| is_written) else {
            return;
        };
        let work =
            self.post(move |pipeline| pipeline.context.upload_linear(resource, part, area, place));
        surface.uploaded.store(work, Ordering::Relaxed);
    }
}

pub(super) fn lock(owner: Owner, request: u64) -> u32 {
    let (Some(state), Ok(asked)) = (owner.get(), Request::read(request)) else {
        return result::INVALID_ARGUMENT;
    };
    let surface = asked.surface;
    tracing::trace!(part = asked.part, how = asked.how.0, "lock");
    if asked.how.has(How::ONLY_TELLS) || surface.memory.is_some() {
        if !asked.how.has(How::READ_ONLY) {
            state.finish_reads(surface);
        }
        return result::OK;
    }
    let Some(resource) = surface.resource else {
        return result::INVALID_ARGUMENT;
    };
    let found = match &resource.contained {
        Contained::Buffer(storage) => state.lock_buffer(resource, storage, &asked),
        Contained::Texture(texture) => state.lock_texture(surface, texture, &asked),
    };
    match found {
        Ok(Some(found)) => result::of(asked.tell(found)),
        Ok(None) => STILL_DRAWING,
        Err(error) => answer(Err(error)),
    }
}

pub(super) fn lock_at_once(owner: Owner, request: u64) -> u32 {
    const NO_OVERWRITE: u32 = 1 << 0;
    const DISCARD: u32 = 1 << 1;
    const HAS_RANGE: u32 = 1 << 2;
    const ONLY_TELLS: u32 = 1 << 6;
    const COOKIE: u64 = 1;
    let mut asked = Fields::new(request);
    let read = || -> Result<_, NtStatus> {
        let resource = asked.pointer()?;
        let [_, flags] = asked.words()?;
        let [start, ..] = asked.words::<6>()?;
        let answers = [asked.skip_pointer(), asked.skip_pointer(), asked.place()];
        Ok((resource, flags, start, answers))
    };
    let mut read = read;
    let (Some(state), Ok((resource, flags, start, answers))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    if flags & ONLY_TELLS != 0 {
        return result::OK;
    }
    let resource = find::<Surface>(resource).and_then(|surface| surface.resource);
    let Some((resource, Contained::Buffer(storage))) =
        resource.map(|resource| (resource, &resource.contained))
    else {
        return result::NOT_IMPLEMENTED;
    };
    let place = match flags & (NO_OVERWRITE | DISCARD) {
        DISCARD => storage.leave(state.device, &state.recorder.releases),
        NO_OVERWRITE => Ok(storage.latest()),
        _ => return result::NOT_IMPLEMENTED,
    };
    let Some(mapped) = place.ok().and_then(|place| place.mapped()) else {
        return result::NOT_IMPLEMENTED;
    };
    let offset = if flags & HAS_RANGE != 0 { start } else { 0 };
    let [cookie_at, data_at, lens_at] = answers;
    let tell = || {
        write_pointer(cookie_at, COOKIE)?;
        write_pointer(data_at, mapped + u64::from(offset))?;
        User::new(lens_at).write_all(&[resource.len as u32; 2])
    };
    result::of(tell())
}

pub(super) fn unlock_at_once(_owner: u64, _request: u64) -> u32 {
    result::OK
}

pub(super) fn follow(owner: Owner, request: u64) -> u32 {
    let resource = Fields::new(request).pointer();
    let surface = resource.ok().and_then(find::<Surface>);
    let (Some(state), Some(resource)) = (owner.get(), surface.and_then(|surface| surface.resource))
    else {
        return result::INVALID_ARGUMENT;
    };
    if let Contained::Buffer(storage) = &resource.contained {
        storage.follow(|place| state.post_move(resource, storage, place));
    }
    result::OK
}

pub(super) fn unlock(owner: Owner, request: u64) -> u32 {
    let read = || -> Result<_, NtStatus> {
        let mut asked = Fields::new(request);
        Ok((asked.pointer()?, asked.word()?))
    };
    let (Some(state), Ok((resource, part))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    let Some(surface) = find::<Surface>(resource) else {
        return result::INVALID_ARGUMENT;
    };
    let part = surface.subresource(part);
    let lock = {
        let mut locks = state.locks.lock();
        let is_it = |lock: &Lock| std::ptr::eq(lock.surface, surface) && lock.part == part;
        let index = locks.iter().position(is_it);
        index.map(|index| locks.swap_remove(index))
    };
    if let Some(lock) = lock {
        state.unlock(lock);
    }
    result::OK
}
