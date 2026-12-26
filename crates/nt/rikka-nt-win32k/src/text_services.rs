use rikka_nt_kernel::subsystem::{call_user, current_thread_id};

use crate::events::{Event, event};
use crate::hooks::{self, Data};
use crate::messages::Message;
use crate::session::Session;
use crate::threads;

const ROUTINE: usize = 58;
const CLIENT_CALL_NOTICE: u32 = 127;

const WANTS_FOCUS: u32 = 0x200;
const BY_PROGRAM: i32 = 2;

pub(crate) fn tell_of_focus(session: &Session, window: u32, has_focus: bool) {
    let Ok(thread) = threads::current(session) else {
        return;
    };
    let number = if has_focus {
        event::KEYBOARD_CAME
    } else {
        event::KEYBOARD_WENT
    };
    let layout = session.input.layout();
    let event = Event {
        number,
        window: window.into(),
        object: layout.map_or(0, |layout| layout.identifier as i32),
        child: BY_PROGRAM,
    };
    let time = thread.focus_moment();
    session.event_hooks.notify_at(session, event, time);
    if thread.queue.record.text_services() & WANTS_FOCUS == 0 {
        return;
    }
    let Ok(routine) = session.client_routine(ROUTINE) else {
        return;
    };
    let block = [
        number.into(),
        0,
        0,
        routine,
        0,
        window.into(),
        current_thread_id().into(),
        i64::from(event.object) as u64,
        event.child as u64,
        time.into(),
        0,
        0,
    ];
    let block: Vec<u8> = block
        .iter()
        .flat_map(|word: &u64| word.to_le_bytes())
        .collect();
    if let Err(status) = call_user(CLIENT_CALL_NOTICE, block.len(), |_| block) {
        tracing::debug!(%status, "text services failed");
    }
}

pub(crate) fn see(session: &Session, message: &mut Message, is_removed: bool) {
    const WM_NULL: u32 = 0;
    const WM_CHAR: u32 = 0x0102;
    const POINTER: [u32; 4] = [0x0242, 0x0243, 0x0246, 0x0247];
    const FIRST_NAMED: u32 = 0xc000;
    let is_wanted = message.number == WM_CHAR
        || POINTER.contains(&message.number)
        || message.number >= FIRST_NAMED;
    if !is_wanted {
        return;
    }
    let is_ready =
        threads::current(session).is_ok_and(|thread| thread.queue.record.text_services() != 0);
    let Ok(routine) = session.client_routine(ROUTINE) else {
        return;
    };
    if !is_ready {
        return;
    }
    let mut data = Data::Message(*message);
    let is_eaten =
        hooks::run_framework(routine, hooks::GET_MESSAGE, is_removed.into(), &mut data) != 0;
    if is_eaten && message.number == WM_CHAR {
        message.number = WM_NULL;
    }
}
