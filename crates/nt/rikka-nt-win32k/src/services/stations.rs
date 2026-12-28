use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes, UnicodeString};
use rikka_nt_kernel::subsystem::{
    ObjectRef, User, close_handle, current_thread_id, last_component, person_identifier,
    set_last_error,
};

use super::session;
use crate::session::Session;
use crate::stations::{Desktop, Place, Station, open_desktop, open_station};

static STATION: AtomicU64 = AtomicU64::new(0);

fn answer(made: Result<Handle, NtStatus>) -> u64 {
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const ERROR_INVALID_HANDLE: u32 = 6;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    made.map_or_else(
        |status| {
            set_last_error(match status {
                NtStatus::OBJECT_NAME_NOT_FOUND => ERROR_FILE_NOT_FOUND,
                NtStatus::INVALID_HANDLE | NtStatus::OBJECT_TYPE_MISMATCH => ERROR_INVALID_HANDLE,
                _ => ERROR_INVALID_PARAMETER,
            });
            0
        },
        |handle| handle.0,
    )
}

fn find_station(name: User<ObjectAttributes>, may_make: bool) -> u64 {
    let find = || {
        let session = Session::current()?;
        let name = last_component(name)?;
        session.stations.station(&name, may_make).map(open_station)
    };
    answer(find())
}

pub(super) fn open(name: User<ObjectAttributes>, _access: u32) -> u64 {
    find_station(name, false)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    name: User<ObjectAttributes>,
    _access: u32,
    _layout: u64,
    _layout_offset: u32,
    _tables_offset: u32,
    _keyboard: u64,
    _language: u64,
    _locale: u32,
) -> u64 {
    find_station(name, true)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_extended(
    name: User<ObjectAttributes>,
    _access: u32,
    _layout: u64,
    _layout_offset: u32,
    _tables_offset: u32,
    _keyboard: u64,
    _language: u64,
    _locale: u32,
    _flags: u32,
) -> u64 {
    find_station(name, true)
}

pub(super) fn of_process() -> u64 {
    let known = STATION.load(Ordering::Acquire);
    if known != 0 {
        return known;
    }
    let Some(session) = session() else {
        return 0;
    };
    let handle = open_station(session.stations.first());
    match STATION.compare_exchange(0, handle.0, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => handle.0,
        Err(known) => {
            let _ = close_handle(handle);
            known
        }
    }
}

pub(super) fn set_of_process(station: Handle) -> bool {
    let is_station = matches!(Place::of_handle(station), Some(Place::Station(_)));
    if is_station {
        STATION.store(station.0, Ordering::Release);
    }
    is_station
}

fn station_for(name: User<ObjectAttributes>) -> Result<Arc<Station>, NtStatus> {
    let root = name.read()?.root_directory;
    let station = if root == Handle::NULL {
        Handle(of_process())
    } else {
        root
    };
    ObjectRef::from_handle(station)?
        .downcast()
        .ok_or(NtStatus::OBJECT_TYPE_MISMATCH)
}

fn find_desktop(name: User<ObjectAttributes>, may_make: bool) -> u64 {
    let find = || {
        let station = station_for(name)?;
        station
            .desktop(&last_component(name)?, may_make)
            .map(open_desktop)
    };
    answer(find())
}

pub(super) fn open_desktop_by_name(name: User<ObjectAttributes>, _flags: u32, _access: u32) -> u64 {
    find_desktop(name, false)
}

pub(super) fn create_desktop(
    name: User<ObjectAttributes>,
    _device: User<UnicodeString>,
    _mode: u64,
    _flags: u32,
    _access: u32,
    _heap_len: u32,
) -> u64 {
    find_desktop(name, true)
}

pub(super) fn open_input_desktop(_flags: u32, _inherits: bool, _access: u32) -> u64 {
    session().map_or(0, |session| {
        open_desktop(session.stations.first_desktop()).0
    })
}

fn desktop_of(handle: Handle) -> Option<Arc<Desktop>> {
    ObjectRef::from_handle(handle).ok()?.downcast()
}

pub(super) fn of_thread(thread: u32) -> u64 {
    let Some(session) = session() else {
        return 0;
    };
    let thread = if thread == 0 {
        current_thread_id()
    } else {
        thread
    };
    let Some(state) = session.threads.get(thread) else {
        return 0;
    };
    let known = state.desktop.load(Ordering::Acquire);
    if known != 0 {
        return known;
    }
    let handle = open_desktop(session.stations.first_desktop()).0;
    state.desktop.store(handle, Ordering::Release);
    handle
}

pub(super) fn open_of_thread(thread: u32, _flags: u32, _inherits: bool, _access: u32) -> u64 {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    let Some(session) = session() else {
        return 0;
    };
    let Some(state) = session.threads.get(thread) else {
        set_last_error(ERROR_INVALID_PARAMETER);
        return 0;
    };
    let known = state.desktop.load(Ordering::Relaxed);
    let desktop = desktop_of(Handle(known)).filter(|_| known != 0);
    open_desktop(desktop.unwrap_or_else(|| session.stations.first_desktop())).0
}

pub(super) fn input_desktop() -> u64 {
    open_input_desktop(0, false, 0)
}

pub(super) fn set_of_thread(desktop: Handle) -> bool {
    let state = session().and_then(|session| session.threads.get(current_thread_id()));
    match (state, desktop_of(desktop)) {
        (Some(state), Some(_)) => {
            state.desktop.store(desktop.0, Ordering::Release);
            true
        }
        _ => false,
    }
}

pub(super) fn switch_desktop(desktop: Handle, _flags: u32, _fade: u32) -> bool {
    desktop_of(desktop).is_some()
}

pub(super) fn close(place: Handle) -> bool {
    Place::of_handle(place).is_some() && close_handle(place).is_ok()
}

pub(super) fn names(station: Handle, len: u32, to: User<u8>, needed: User<u32>) -> u64 {
    const BUFFER_TOO_SMALL: NtStatus = NtStatus(0xc000_0023);
    let list = || -> Result<(), NtStatus> {
        let names = if station == Handle::NULL {
            Session::current()?.stations.names()
        } else {
            let station = ObjectRef::from_handle(station)?.downcast::<Station>();
            station
                .ok_or(NtStatus::OBJECT_TYPE_MISMATCH)?
                .desktop_names()
        };
        let text: Vec<u8> = names
            .iter()
            .flat_map(|name| name.encode_utf16().chain([0]))
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let whole = (text.len() + 8) as u32;
        needed.write(whole)?;
        if whole > len {
            return Err(BUFFER_TOO_SMALL);
        }
        let mut bytes = whole.to_le_bytes().to_vec();
        bytes.extend((names.len() as u32).to_le_bytes());
        bytes.extend(text);
        to.write_all(&bytes)
    };
    list().map_or_else(|status| status.0.into(), |()| 0)
}

pub(super) fn information(
    object: Handle,
    index: u32,
    to: User<u8>,
    len: u32,
    needed: User<u32>,
) -> bool {
    const FLAGS: u32 = 1;
    const NAME: u32 = 2;
    const KIND: u32 = 3;
    const PERSON: u32 = 4;
    const TAKES_INPUT: u32 = 6;
    const IS_VISIBLE: u32 = 1;
    const ERROR_INVALID_HANDLE: u32 = 6;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    let Some(place) = Place::of_handle(object) else {
        set_last_error(ERROR_INVALID_HANDLE);
        return false;
    };
    let words = |words: &[u32]| words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let text = |text: &str| {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>()
    };
    let bytes: Vec<u8> = match index {
        FLAGS => words(&[0, 0, IS_VISIBLE]),
        NAME => text(place.name()),
        KIND => text(place.kind()),
        PERSON => person_identifier(),
        TAKES_INPUT => words(&[1]),
        _ => return false,
    };
    if let Some(needed) = needed.given() {
        let _ = needed.write(bytes.len() as u32);
    }
    if bytes.len() > len as usize {
        set_last_error(ERROR_INSUFFICIENT_BUFFER);
        return false;
    }
    to.write_all(&bytes).is_ok()
}
