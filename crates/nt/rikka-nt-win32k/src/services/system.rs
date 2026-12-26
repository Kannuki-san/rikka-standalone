use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_kernel::subsystem::{DONE, Reply, User};

use super::session;
use crate::events::{Event, EventHook};
use crate::hooks::{self, Data};
use crate::messages::Message;
use crate::session::Session;
use crate::worlds;

pub(super) fn connect(_process: u64, len: u32, data: User<u8>) -> Reply {
    Session::current()?.connect(data, len)?;
    DONE
}

pub(super) fn accept() -> bool {
    true
}

pub(super) fn interface_context(_process: Handle, to: User<[u32; 2]>) -> bool {
    to.write([0, 0]).is_ok()
}

pub(super) fn remote_state() -> u32 {
    0
}

pub(super) fn dpi_awareness(_process: Handle) -> u32 {
    session().map_or(0, |session| {
        worlds::context_of_process(session.display.fineness())
    })
}

pub(super) fn set_dpi_awareness(context: u32, _process: u64) -> bool {
    session().is_some_and(|session| {
        let memories = [&session.shared, &session.desktop];
        worlds::enter(context, memories).is_ok()
    })
}

pub(super) fn dpi() -> u32 {
    session().map_or(96, |session| session.dots().0.into())
}

const SCALE_INFORMATION_WORDS: usize = 0x60 / 4;

pub(super) fn monitor_dpi(_monitor: u64, _kind: u32, x: User<u32>, y: User<u32>) -> bool {
    let dots = dpi();
    x.write(dots).is_ok() && y.write(dots).is_ok()
}

fn scale_information(to: User<[u32; SCALE_INFORMATION_WORDS]>) -> bool {
    const SCALE: usize = 2;
    let mut information = [0; SCALE_INFORMATION_WORDS];
    information[SCALE] = dpi() * 100 / 96;
    to.write(information).is_ok()
}

pub(super) fn monitor_scale(_monitor: u64, to: User<[u32; SCALE_INFORMATION_WORDS]>) -> Reply {
    if !scale_information(to) {
        return Err(NtStatus::ACCESS_VIOLATION);
    }
    DONE
}

pub(super) fn window_scale(_window: u64, to: User<[u32; SCALE_INFORMATION_WORDS]>) -> bool {
    scale_information(to)
}

pub(super) fn set_hook(
    _module: u64,
    _name: u64,
    thread: u32,
    kind: i32,
    routine: u64,
    flags: u32,
) -> u64 {
    const IS_ANSI: u32 = 2;
    session().map_or(0, |session| {
        let thread = (thread != 0).then_some(thread);
        let is_ansi = flags & IS_ANSI != 0;
        session
            .hooks
            .install(session, kind, routine, thread, is_ansi)
            .into()
    })
}

pub(super) fn remove_hook(hook: u64) -> bool {
    session().is_some_and(|session| session.hooks.uninstall(session, hook as u32))
}

pub(super) fn remove_hook_routine(kind: i32, routine: u64) -> bool {
    session().is_some_and(|session| session.hooks.uninstall_routine(session, kind, routine))
}

pub(super) fn call_next_hook(code: u32, wide: u64, long: u64, _is_ansi: bool) -> u64 {
    session().map_or(0, |session| hooks::run_next(session, code, wide, long))
}

pub(super) fn filter_message(at: User<Message>, code: u32) -> bool {
    let (Some(session), Ok(message)) = (session(), at.read()) else {
        return false;
    };
    let mut data = Data::Message(message);
    let is_taken = [hooks::SYSTEM_MESSAGE_FILTER, hooks::MESSAGE_FILTER]
        .into_iter()
        .any(|kind| {
            hooks::run(session, kind, code, 0, &mut data).is_some_and(|answer| answer != 0)
        });
    if let Data::Message(message) = data {
        let _ = at.write(message);
    }
    is_taken
}

#[allow(clippy::too_many_arguments)]
pub(super) fn set_event_hook(
    first: u32,
    last: u32,
    _module: u64,
    _name: u64,
    routine: u64,
    process: u32,
    thread: u32,
    flags: u32,
) -> u64 {
    session().map_or(0, |session| {
        let hook = EventHook {
            first,
            last,
            routine,
            process,
            thread,
            flags,
        };
        session.event_hooks.install(session, hook)
    })
}

pub(super) fn remove_event_hook(hook: u64) -> bool {
    session().is_some_and(|session| session.event_hooks.uninstall(session, hook))
}

pub(super) fn notify_event(number: u32, window: u64, object: i32, child: i32) -> u64 {
    if let Some(session) = session() {
        let event = Event {
            number,
            window,
            object,
            child,
        };
        session.event_hooks.notify(session, event);
    }
    0
}

pub(super) fn nothing() -> u64 {
    0
}

pub(super) fn map_object(handle: u64) -> u64 {
    session().map_or(0, |session| {
        let windows = session.windows.lock();
        let handle = handle as u32;
        let window = windows
            .resolve(handle)
            .and_then(|handle| windows.get(handle))
            .map(|window| window.at);
        let at = window.or_else(|| windows.menus.get(handle).map(|menu| menu.at));
        at.map_or(0, |at| session.desktop.address() + at as u64)
    })
}

pub(super) fn load_looks() -> bool {
    crate::looks::load()
}

pub(super) fn set_own_hook(kind: i32, routine: u64, flags: u32) -> u64 {
    let thread = rikka_nt_kernel::subsystem::current_thread_id();
    set_hook(0, 0, thread, kind, routine, flags)
}

pub(super) fn take_routines() -> Reply {
    DONE
}

pub(super) fn is_interactive(logon: User<[u32; 2]>) -> bool {
    logon.read().is_ok()
}

pub(super) fn station_information(to: User<[u32; 10]>) -> bool {
    to.write([0; 10]).is_ok()
}
