use rikka_nt_abi::NtStatus;
use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{DONE, Reply, User, copy_in, copy_out, set_last_error};

use super::window;
use crate::session::Session;
use crate::text::write_terminated;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_CLIPBOARD_NOT_OPEN: u32 = 1418;

fn session() -> Option<&'static Session> {
    let session = super::session()?;
    session.clipboard.follow(session);
    Some(session)
}

fn or_error(is_done: bool, error: u32) -> bool {
    if !is_done {
        set_last_error(error);
    }
    is_done
}

pub(super) fn open(handle: u64, _is_emptied: User<u32>) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let handle = match handle {
        0 => 0,
        handle => match window(session, handle) {
            Some(handle) => handle,
            None => return false,
        },
    };
    or_error(session.clipboard.open(handle), ERROR_ACCESS_DENIED)
}

pub(super) fn close() -> bool {
    session()
        .is_some_and(|session| or_error(session.clipboard.close(session), ERROR_CLIPBOARD_NOT_OPEN))
}

pub(super) fn empty() -> bool {
    session()
        .is_some_and(|session| or_error(session.clipboard.empty(session), ERROR_CLIPBOARD_NOT_OPEN))
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct SetData {
    is_memory: u32,
    changes_sequence: u32,
}

unsafe impl Plain for SetData {}

pub(super) fn set(format: u32, handle: u64, data: User<SetData>) -> bool {
    let (Some(session), Ok(data)) = (session(), data.read()) else {
        return false;
    };
    let is_memory = data.is_memory != 0 && handle != 0;
    let is_made = data.changes_sequence == 0;
    session.clipboard.set(format, handle, is_memory, is_made);
    true
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct GetData {
    format: u32,
    is_memory: u32,
    locale: u64,
}

unsafe impl Plain for GetData {}

pub(super) fn get(format: u32, data: User<GetData>) -> u64 {
    let Some(session) = session() else {
        return 0;
    };
    let Some((format, handle, is_memory)) = session.clipboard.get(session, format) else {
        return 0;
    };
    let answer = GetData {
        format,
        is_memory: is_memory.into(),
        locale: 0,
    };
    match data.write(answer) {
        Ok(()) => handle,
        Err(_) => 0,
    }
}

pub(super) fn keep_memory(from: u64, len: u32) -> u64 {
    let mut bytes = vec![0; len as usize];
    match session() {
        Some(session) if copy_in(from, &mut bytes).is_ok() => {
            session.clipboard.begin_transfer(bytes)
        }
        _ => 0,
    }
}

pub(super) fn take_memory(handle: u64, to: u64, len: u32, needed: User<u32>) -> Reply {
    let session = session().ok_or(NtStatus::UNSUCCESSFUL)?;
    let bytes = session
        .clipboard
        .transfer(handle)
        .ok_or(NtStatus::INVALID_HANDLE)?;
    if let Some(needed) = needed.given() {
        needed.write(bytes.len() as u32)?;
    }
    if to == 0 || (len as usize) < bytes.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    copy_out(to, &bytes)?;
    DONE
}

pub(super) fn has(format: u32) -> bool {
    session().is_some_and(|session| session.clipboard.formats().contains(&format))
}

pub(super) fn count() -> u32 {
    session().map_or(0, |session| session.clipboard.formats().len() as u32)
}

pub(super) fn next(format: u32) -> u32 {
    session().map_or(0, |session| {
        let formats = session.clipboard.formats();
        let index = match format {
            0 => Some(0),
            format => formats
                .iter()
                .position(|known| *known == format)
                .map(|index| index + 1),
        };
        set_last_error(0);
        index
            .and_then(|index| formats.get(index).copied())
            .unwrap_or_default()
    })
}

pub(super) fn preferred(wanted: User<u32>, count: i32) -> i32 {
    const NONE_OF_THEM: i32 = -1;
    let Some(session) = session() else {
        return 0;
    };
    let formats = session.clipboard.formats();
    if formats.is_empty() {
        return 0;
    }
    (0..count.max(0) as usize)
        .filter_map(|index| wanted.at(index).read().ok())
        .find(|format| formats.contains(format))
        .map_or(NONE_OF_THEM, |format| format as i32)
}

pub(super) fn updated_formats(to: User<u32>, room: u32, count: User<u32>) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let formats = session.clipboard.formats();
    count.write(formats.len() as u32).is_ok()
        && formats.len() <= room as usize
        && to.write_all(&formats).is_ok()
}

pub(super) fn format_name(format: u32, to: User<u16>, room: i32) -> i32 {
    let Some(session) = session() else {
        return 0;
    };
    if format < 0xc000 {
        return 0;
    }
    let name = session.windows.lock().atoms.text(format as u16);
    write_terminated(to.address(), room.max(0) as usize, &name, false)
        .map_or(0, |written| written as i32)
}

pub(super) fn owner() -> u64 {
    session().map_or(0, |session| session.clipboard.owner().into())
}

pub(super) fn opener() -> u64 {
    session().map_or(0, |session| session.clipboard.opener().into())
}

pub(super) fn sequence() -> u32 {
    session().map_or(0, |session| session.clipboard.sequence())
}

pub(super) fn listen(handle: u64) -> bool {
    session().is_some_and(|session| {
        window(session, handle).is_some_and(|handle| session.clipboard.listen(handle))
    })
}

pub(super) fn stop_listening(handle: u64) -> bool {
    session().is_some_and(|session| {
        window(session, handle).is_some_and(|handle| session.clipboard.stop_listening(handle))
    })
}

pub(super) fn viewer() -> u64 {
    session().map_or(0, |session| session.clipboard.viewer().into())
}

pub(super) fn set_viewer(handle: u64) -> u64 {
    let Some(session) = session() else {
        return 0;
    };
    let handle = match handle {
        0 => Some(0),
        handle => window(session, handle),
    };
    handle.map_or(0, |handle| {
        session.clipboard.set_viewer(session, handle).into()
    })
}

pub(super) fn remove_viewer(handle: u64, next: u64) -> bool {
    session().is_some_and(|session| {
        window(session, handle).is_some_and(|handle| {
            session
                .clipboard
                .remove_viewer(session, handle, next as u32)
        })
    })
}

pub(super) fn metadata(format: u32, to: User<[u32; 3]>) -> bool {
    const VERSION: u32 = 1;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_NOT_FOUND: u32 = 1168;
    let Some(session) = session() else {
        return false;
    };
    if to.read().is_ok_and(|[version, ..]| version != VERSION) {
        return or_error(false, ERROR_INVALID_PARAMETER);
    }
    match session.clipboard.describe(format) {
        Some((is_delayed, is_made)) => {
            let told = to.write([VERSION, is_delayed.into(), is_made.into()]);
            or_error(told.is_ok(), ERROR_INVALID_PARAMETER)
        }
        None => or_error(false, ERROR_NOT_FOUND),
    }
}

pub(super) fn access_of(process: u32, to: User<u32>) -> bool {
    const ALL: u32 = 3;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    let is_known =
        super::session().is_some_and(|session| !session.threads.of_process(process).is_empty());
    or_error(is_known && to.write(ALL).is_ok(), ERROR_INVALID_PARAMETER)
}
