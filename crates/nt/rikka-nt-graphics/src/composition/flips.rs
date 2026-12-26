use std::collections::{HashMap, VecDeque};

use std::sync::{Arc, Weak};

use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_kernel::subsystem::{DONE, ObjectRef, Reply, User};
use rikka_sync::Mutex;

use super::surfaces::{Shown, Surface, surface_behind};
use crate::driver::SharedPicture;
use crate::fences::{self, Fence};
use crate::kmt::structures;
use crate::shared::Shared;

const KIND: &str = "FlipManager";
const ALL_ACCESS: u32 = 0x001f_0003;

structures! {
    Item {
        name: [u8; 16],
        len: u32,
        padding: u32,
        value: u64,
    }
    Look {
        flags: u32,
        source: [i32; 4],
        alpha: u32,
        way: [f32; 6],
        color_space: u32,
        more_flags: u32,
        margins: [f32; 4],
    }
}

mod name {
    pub(super) const LOOK: [u8; 16] = 0x002058ee_e3d4_4092_afe3_bd372f300335_u128.to_be_bytes();
    pub(super) const SURFACE: [u8; 16] = 0xd7734341_8032_4610_bc01_e5ef3d219339_u128.to_be_bytes();
    pub(super) const REPORT_KIND: [u8; 16] =
        0xc61fb26f_e968_4c5e_9baa_e64d8c4362a8_u128.to_be_bytes();
    pub(super) const STATUS: [u8; 16] = 0xf62b137d_7b81_414b_b835_ad0cd16dee32_u128.to_be_bytes();
}

fn stored([a, b, c, d, e, f, g, h, rest @ ..]: [u8; 16]) -> [u8; 16] {
    let mut name = [d, c, b, a, f, e, h, g, 0, 0, 0, 0, 0, 0, 0, 0];
    name[8..].copy_from_slice(&rest);
    name
}

fn item<T: rikka_nt_abi::Plain>(
    items: User<Item>,
    count: u32,
    wanted: [u8; 16],
) -> Result<Option<T>, NtStatus> {
    let wanted = stored(wanted);
    let items = items.read_all(count as usize)?;
    let found = items
        .iter()
        .find(|item| item.name == wanted && item.len as usize >= size_of::<T>());
    found.map(|item| User::new(item.value).read()).transpose()
}

#[derive(Debug)]
struct Buffer {
    picture: SharedPicture,
    uses: Mutex<u32>,
    is_free: ObjectRef,
}

impl Buffer {
    fn lend(self: &Arc<Self>) -> Result<Lent, NtStatus> {
        let mut uses = self.uses.lock();
        *uses += 1;
        self.is_free.clear_event()?;
        Ok(Lent(self.clone()))
    }
}

#[derive(Debug)]
struct Lent(Arc<Buffer>);

impl Drop for Lent {
    fn drop(&mut self) {
        let mut uses = self.0.uses.lock();
        *uses -= 1;
        if *uses == 0
            && let Err(status) = self.0.is_free.set_event()
        {
            tracing::warn!(%status, "failed to free texture");
        }
    }
}

#[derive(Debug)]
struct Content {
    number: u64,
    surface: Arc<Surface>,
    buffer: Option<Arc<Buffer>>,
    look: Option<Look>,
}

#[derive(Debug, Default)]
struct State {
    buffers: HashMap<u64, Arc<Buffer>>,
    contents: Vec<Content>,
    last_number: u64,
    presents: u64,
    is_status_told: bool,
    reports: VecDeque<Vec<u8>>,
}

#[derive(Debug)]
struct Flips {
    state: Mutex<State>,
    retired: Option<Arc<Fence>>,
    has_reports: ObjectRef,
    is_lost: ObjectRef,
}

impl Flips {
    fn behind(handle: Handle) -> Result<Arc<Self>, NtStatus> {
        ObjectRef::from_handle(handle)?
            .downcast()
            .ok_or(NtStatus::OBJECT_TYPE_MISMATCH)
    }

    fn shown(&self, number: u64) -> Result<(), NtStatus> {
        const STATUS_KIND: u32 = 1;
        const QUEUED: u64 = 0;
        if let Some(fence) = self.retired.as_ref().filter(|_| number > 1) {
            fences::signal(fence, number - 1)?;
        }
        let mut state = self.state.lock();
        if !state.is_status_told {
            return Ok(());
        }
        let status = [number, number, QUEUED].map(u64::to_le_bytes);
        let mut report = Vec::new();
        for (name, value) in [
            (name::REPORT_KIND, &STATUS_KIND.to_le_bytes()[..]),
            (name::STATUS, status.as_flattened()),
        ] {
            report.extend(stored(name));
            report.extend((value.len() as u32).to_le_bytes());
            report.extend(value);
        }
        state.reports.push_back(report);
        self.has_reports.set_event()
    }
}

#[derive(Debug)]
struct Passing {
    flips: Weak<Flips>,
    number: u64,
}

impl Drop for Passing {
    fn drop(&mut self) {
        if let Some(flips) = self.flips.upgrade()
            && let Err(status) = flips.shown(self.number)
        {
            tracing::warn!(%status, "failed to tell of present");
        }
    }
}

#[derive(Debug)]
pub(crate) struct Kept {
    texture: Lent,
    _present: Arc<Passing>,
}

#[derive(Debug)]
struct Flip {
    surface: Arc<Surface>,
    look: Option<Look>,
    kept: Kept,
}

#[derive(Debug)]
pub(super) struct Token {
    flips: Mutex<Vec<Flip>>,
}

impl Token {
    pub(super) fn show(&self, drawn: Option<&(Arc<Fence>, u64)>) {
        let flips = std::mem::take(&mut *self.flips.lock());
        for flip in flips {
            let buffer = flip.kept.texture.0.clone();
            let source = flip.look.map(|look| look.source);
            let color_space = flip.look.map_or(0, |look| look.color_space);
            if let Some(look) = flip.look {
                flip.surface.look(look.alpha, look.way);
            }
            let shown = Shown::of_texture(&flip.surface, source, color_space, flip.kept);
            buffer.picture.show(drawn.cloned(), shown);
        }
    }
}

pub(crate) fn create_flips(retired: Handle, handle: User<Handle>) -> Reply {
    let retired = if retired.is_null() {
        None
    } else {
        fences::shared(&ObjectRef::from_handle(retired)?)
    };
    let flips = Flips {
        state: Mutex::default(),
        retired,
        has_reports: ObjectRef::new_event(true),
        is_lost: ObjectRef::new_event(true),
    };
    handle.write(ObjectRef::new(KIND, Arc::new(flips)).open(ALL_ACCESS))?;
    DONE
}

pub(crate) fn open_flips(
    flips: Handle,
    end: u32,
    handle: User<Handle>,
    has_reports: User<Handle>,
) -> Reply {
    const PRODUCER: u32 = 1;
    if end != PRODUCER {
        return Err(NtStatus::NOT_SUPPORTED);
    }
    let object = ObjectRef::from_handle(flips)?;
    let flips = Flips::behind(flips)?;
    if let Some(has_reports) = has_reports.given() {
        has_reports.write(flips.has_reports.open(ALL_ACCESS))?;
    }
    handle.write(object.open(ALL_ACCESS))?;
    DONE
}

pub(crate) fn lost_event_of_flips(flips: Handle, handle: User<Handle>) -> Reply {
    handle.write(Flips::behind(flips)?.is_lost.open(ALL_ACCESS))?;
    DONE
}

pub(crate) fn add_buffer(
    flips: Handle,
    number: User<u64>,
    texture: Handle,
    _adapter: User<u64>,
    _count: u32,
    _items: User<Item>,
) -> Reply {
    let flips = Flips::behind(flips)?;
    let texture = Shared::behind(texture)?;
    let is_free = ObjectRef::new_event(true);
    is_free.set_event()?;
    let buffer = Buffer {
        picture: SharedPicture::open(&texture)?,
        uses: Mutex::default(),
        is_free,
    };
    let mut state = flips.state.lock();
    state.last_number += 1;
    let given = state.last_number;
    number.write(given)?;
    state.buffers.insert(given, Arc::new(buffer));
    DONE
}

pub(crate) fn remove_buffer(flips: Handle, number: User<u64>) -> Reply {
    let flips = Flips::behind(flips)?;
    let gone = flips.state.lock().buffers.remove(&number.read()?);
    gone.ok_or(NtStatus::INVALID_PARAMETER)?;
    DONE
}

pub(crate) fn event_of_buffer(flips: Handle, number: User<u64>, handle: User<Handle>) -> Reply {
    let flips = Flips::behind(flips)?;
    let buffer = flips.state.lock().buffers.get(&number.read()?).cloned();
    let buffer = buffer.ok_or(NtStatus::INVALID_PARAMETER)?;
    handle.write(buffer.is_free.open(ALL_ACCESS))?;
    DONE
}

pub(crate) fn add_content(
    flips: Handle,
    number: User<u64>,
    count: u32,
    items: User<Item>,
) -> Reply {
    let flips = Flips::behind(flips)?;
    let named: Option<[u64; 2]> = item(items, count, name::SURFACE)?;
    let [surface, _adapter] = named.ok_or(NtStatus::INVALID_PARAMETER)?;
    let surface = surface_behind(Handle(surface))?;
    let mut state = flips.state.lock();
    state.last_number += 1;
    let given = state.last_number;
    number.write(given)?;
    state.contents.push(Content {
        number: given,
        surface,
        buffer: None,
        look: None,
    });
    DONE
}

pub(crate) fn remove_content(flips: Handle, number: User<u64>) -> Reply {
    let flips = Flips::behind(flips)?;
    let number = number.read()?;
    flips
        .state
        .lock()
        .contents
        .retain(|content| content.number != number);
    DONE
}

pub(crate) fn set_content(
    flips: Handle,
    number: User<u64>,
    buffer: User<u64>,
    count: u32,
    items: User<Item>,
) -> Reply {
    let flips = Flips::behind(flips)?;
    let (number, buffer) = (number.read()?, buffer.read()?);
    let look = item(items, count, name::LOOK)?;
    let mut state = flips.state.lock();
    let buffer = state.buffers.get(&buffer).cloned();
    let content = state
        .contents
        .iter_mut()
        .find(|content| content.number == number)
        .ok_or(NtStatus::INVALID_PARAMETER)?;
    content.buffer = buffer;
    if look.is_some() {
        content.look = look;
    }
    DONE
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_flip_token(
    flips: Handle,
    _adapter: User<u64>,
    _time: User<u64>,
    _flags: u32,
    _count: u32,
    _items: User<Item>,
    token: User<Handle>,
    number: User<u64>,
    _place: u64,
) -> Reply {
    let flips = Flips::behind(flips)?;
    let mut state = flips.state.lock();
    state.presents += 1;
    let present = Arc::new(Passing {
        flips: Arc::downgrade(&flips),
        number: state.presents,
    });
    let taken = state
        .contents
        .iter()
        .filter_map(|content| {
            let texture = content.buffer.as_ref()?.lend();
            Some(texture.map(|texture| Flip {
                surface: content.surface.clone(),
                look: content.look,
                kept: Kept {
                    texture,
                    _present: present.clone(),
                },
            }))
        })
        .collect::<Result<_, _>>()?;
    let made = Token {
        flips: Mutex::new(taken),
    };
    number.write(state.presents)?;
    drop(state);
    let made = ObjectRef::new("CompositionToken", Arc::new(made));
    token.write(made.open(ALL_ACCESS))?;
    DONE
}

pub(crate) fn cancel_presents(flips: Handle, _from: User<u64>) -> Reply {
    Flips::behind(flips)?;
    DONE
}

pub(crate) fn want_reports(flips: Handle, kind: u32, is_wanted: u32) -> Reply {
    const STATUS: u32 = 1;
    let flips = Flips::behind(flips)?;
    if kind == STATUS {
        flips.state.lock().is_status_told = is_wanted != 0;
    } else {
        tracing::debug!(kind, "statistics of presents are not told");
    }
    DONE
}

pub(crate) fn next_report(flips: Handle, len: User<u32>) -> Reply {
    let flips = Flips::behind(flips)?;
    let state = flips.state.lock();
    let next = state.reports.front().ok_or(NtStatus::NO_MORE_ENTRIES)?;
    len.write(next.len() as u32)?;
    DONE
}

pub(crate) fn read_report(flips: Handle, room: u32, to: User<u8>) -> Reply {
    let flips = Flips::behind(flips)?;
    let mut state = flips.state.lock();
    let next = state.reports.front().ok_or(NtStatus::NO_MORE_ENTRIES)?;
    if next.len() > room as usize {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(next)?;
    state.reports.pop_front();
    if state.reports.is_empty() {
        flips.has_reports.clear_event()?;
    }
    DONE
}

pub(crate) fn leave_flips(flips: Handle) -> Reply {
    Flips::behind(flips)?;
    DONE
}

pub(crate) fn is_connected(flips: Handle, _end: u32, answer: User<u8>) -> Reply {
    Flips::behind(flips)?;
    answer.write(1)?;
    DONE
}
