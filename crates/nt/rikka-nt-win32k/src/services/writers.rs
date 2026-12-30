use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{DONE, Reply, User, current_thread_id, set_last_error};

use super::{input, session, window};
use crate::writers::Association;
use crate::writers::method::Method;

const ERROR_INVALID_PARAMETER: u32 = 87;

pub(super) fn turn_off(thread: u32) -> bool {
    const WHOLE_PROCESS: u32 = u32::MAX;
    let Some(session) = session() else {
        return false;
    };
    let thread = match thread {
        WHOLE_PROCESS => None,
        0 => Some(current_thread_id()),
        thread => Some(thread),
    };
    session.writers.turn_off(session, thread);
    true
}

pub(super) fn create(data: u64) -> u64 {
    session().map_or(0, |session| session.writers.create(session, data).into())
}

pub(super) fn destroy(context: u64) -> bool {
    session().is_some_and(|session| session.writers.destroy(session, context as u32))
}

pub(super) fn update(context: u64, what: u32, value: u64) -> bool {
    session().is_some_and(|session| session.writers.update(session, context as u32, what, value))
}

pub(super) fn query(context: u64, what: u32) -> u64 {
    session().map_or(0, |session| session.writers.query(context as u32, what))
}

pub(super) fn associate(handle: u64, context: u64, flags: u32) -> u32 {
    let associated = session().and_then(|session| {
        let window = window(session, handle)?;
        Some(
            session
                .writers
                .associate(session, window, context as u32, flags),
        )
    });
    associated.unwrap_or(Association::Failed) as u32
}

pub(super) fn list(thread: u32, room: u32, to: User<u64>, count: User<u32>) -> Reply {
    const WHOLE_PROCESS: u32 = u32::MAX;
    let session = session().ok_or(NtStatus::UNSUCCESSFUL)?;
    let thread = match thread {
        WHOLE_PROCESS => None,
        0 => Some(current_thread_id()),
        thread => Some(thread),
    };
    let contexts = session.writers.list(thread);
    count.write(contexts.len() as u32)?;
    let shown = contexts.iter().take(room as usize).copied();
    to.write_all(&shown.map(u64::from).collect::<Vec<_>>())?;
    if contexts.len() > room as usize {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    DONE
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct LocaleInformation {
    len: u32,
    flags: u32,
    layout: u64,
    code_page: u32,
    charset: u32,
    reserved: [u32; 2],
    name: [u16; 16],
}

unsafe impl Plain for LocaleInformation {}

pub(super) fn locale(_layout: u64, to: User<LocaleInformation>) -> bool {
    const LEN: usize = size_of::<LocaleInformation>();
    const { assert!(LEN == 0x40) };
    let done = || {
        let mut information = to.read()?;
        if information.len as usize != LEN {
            set_last_error(ERROR_INVALID_PARAMETER);
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let layout = input::keyboard_layout(0);
        information = LocaleInformation {
            layout,
            flags: 0,
            code_page: rikka_nt_kernel::subsystem::code_page().number().into(),
            charset: u32::from(crate::gdi::typography::system_charset()),
            name: [0; 16],
            ..information
        };
        let name = format!("{:08X}", layout as u16);
        for (to, unit) in information.name.iter_mut().zip(name.encode_utf16()) {
            *to = unit;
        }
        to.write(information)
    };
    done().is_ok()
}

pub(super) fn method(about: User<Method>, kind: u32) -> bool {
    const BY_LAYOUT: u32 = 0;
    let done = || {
        let question = about.read().ok()?;
        let answer = session()?.writers.methods.answer(&question);
        about.write(answer).ok()
    };
    kind == BY_LAYOUT && done().is_some()
}

pub(super) fn note_method(method: User<Method>) -> bool {
    let noted = || {
        let method = method.read().ok()?;
        session()?.writers.methods.note(method);
        Some(())
    };
    noted().is_some()
}

pub(super) fn set_hotkey(
    identifier: u32,
    modifiers: u32,
    key: u32,
    layout: u64,
    action: u32,
) -> bool {
    session().is_some_and(|session| {
        session
            .writers
            .set_hotkey(identifier, [modifiers, key], layout, action)
    })
}

pub(super) fn hotkey(
    identifier: u32,
    modifiers: User<u32>,
    key: User<u32>,
    layout: User<u64>,
) -> bool {
    let known = session().and_then(|session| session.writers.hotkey(identifier));
    let Some(([known_modifiers, known_key], known_layout)) = known else {
        return false;
    };
    let layout = layout
        .given()
        .map_or(Ok(()), |layout| layout.write(known_layout));
    layout
        .and_then(|()| modifiers.write(known_modifiers))
        .and_then(|()| key.write(known_key))
        .is_ok()
}

pub(super) fn set_owner(writer: u64, focus: u64) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let mut windows = session.windows.lock();
    let owner = windows
        .get(focus as u32)
        .map_or(0, |_| windows.top_level(focus as u32));
    let Some(writer) = windows.get_mut(writer as u32) else {
        return false;
    };
    writer.owner = owner;
    let handle = writer.handle;
    windows.publish(&session.desktop, handle);
    true
}

pub(super) fn note_status(_window: u64, _is_open: u32, _conversion: u32) -> u64 {
    0
}

pub(super) fn is_shown() -> bool {
    true
}

pub(super) fn check_shown(_window: u64, _is_shown: u32) -> bool {
    true
}

pub(super) fn level(_window: u64) -> u32 {
    0
}

pub(super) fn set_level(_window: u64, _level: u32) -> bool {
    true
}
