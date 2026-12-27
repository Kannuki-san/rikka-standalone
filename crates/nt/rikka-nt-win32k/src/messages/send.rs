use std::sync::Arc;
use std::sync::atomic::Ordering;

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{
    Deadline, call_user, copy_in, current_thread_id, monotonic_nanoseconds, wait_with_event,
};
use rikka_nt_shared::Mutex;

use super::block::Block;
use super::parcel::{Call, Parcel, text_len};
use super::shape::callback;
use super::{Message, WM_GETTEXT, WM_GETTEXTLENGTH, milliseconds};
use crate::hooks;
use crate::layout::client_info;
use crate::session::Session;
use crate::threads::{self, ThreadState, client_field};

#[derive(Debug)]
pub(super) struct Sent {
    window: u32,
    parcel: Parcel,
    from: u32,
    time: u32,
    then: Then,
}

type Reply = Arc<Mutex<Option<(u64, Parcel)>>>;

#[derive(Debug)]
pub(crate) struct Sender {
    thread: Arc<ThreadState>,
    reply: Reply,
    parcel: Parcel,
}

impl Sender {
    fn answer(self, answer: u64, parcel: Parcel) {
        *self.reply.lock() = Some((answer, parcel));
        self.thread.queue.wake();
    }
}

#[derive(Debug)]
pub(crate) struct Incoming {
    from: u32,
    manner: u32,
    sender: Option<Sender>,
}

impl Incoming {
    const SENT: u32 = 1;
    const NOTIFIED: u32 = 2;
    const CALLED_BACK: u32 = 4;
    const REPLIED: u32 = 8;
}

pub(crate) fn incoming(session: &Session) -> (u32, u32) {
    let Ok(thread) = threads::current(session) else {
        return (0, 0);
    };
    let incoming = thread.incoming.lock();
    let last = incoming.last();
    last.map_or((0, 0), |incoming| (incoming.manner, incoming.from))
}

pub(crate) fn reply_early(thread: &ThreadState, answer: u64) -> bool {
    let sender = thread.incoming.lock().last_mut().and_then(|incoming| {
        incoming.manner |= Incoming::REPLIED;
        incoming.sender.take()
    });
    match sender {
        Some(sender) => {
            let parcel = sender.parcel.clone();
            sender.answer(answer, parcel);
            true
        }
        None => false,
    }
}

#[derive(Debug)]
enum Then {
    Nothing,
    Answer(Arc<ThreadState>, Reply),
    Call(Arc<ThreadState>, Routine),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Routine {
    pub(crate) address: u64,
    pub(crate) data: u64,
}

#[derive(Debug)]
pub(super) struct Answered {
    window: u32,
    number: u32,
    routine: Routine,
    answer: u64,
}

impl Answered {
    pub(super) fn tell(&self) {
        let block = Block::new(callback::WORDS).words(&[
            self.window.into(),
            self.number.into(),
            self.routine.data,
            self.answer,
            0,
            self.routine.address,
        ]);
        let called = call_user(block.callback, block.bytes.len(), |at| block.at(at));
        if let Err(status) = called {
            tracing::debug!(%status, "failed to tell of an answer");
        }
    }
}

impl Sent {
    pub(super) fn perform(self, session: &Session) {
        let mut parcel = self.parcel;
        let receiver = threads::current(session).ok();
        let (manner, sender) = match &self.then {
            Then::Nothing => (Incoming::NOTIFIED, None),
            Then::Call(..) => (Incoming::CALLED_BACK, None),
            Then::Answer(sender, reply) => {
                let sender = Sender {
                    thread: sender.clone(),
                    reply: reply.clone(),
                    parcel: parcel.clone(),
                };
                (0, Some(sender))
            }
        };
        let time_before = receiver.as_ref().map_or(0, |receiver| {
            receiver.last_time.swap(self.time, Ordering::Relaxed)
        });
        if let Some(receiver) = &receiver {
            receiver.incoming.lock().push(Incoming {
                from: self.from,
                manner: Incoming::SENT | manner,
                sender,
            });
            receiver.queue.record.set_at_sent(true);
        }
        let answer = deliver(session, self.window, &mut parcel);
        let incoming = receiver.and_then(|receiver| {
            let mut all = receiver.incoming.lock();
            let last = all.pop();
            receiver.last_time.store(time_before, Ordering::Relaxed);
            receiver.queue.record.set_at_sent(!all.is_empty());
            last
        });
        match self.then {
            Then::Nothing => {}
            Then::Answer(..) => {
                if let Some(sender) = incoming.and_then(|incoming| incoming.sender) {
                    sender.answer(answer, parcel);
                }
            }
            Then::Call(sender, routine) => {
                sender.queue.accept_answer(Answered {
                    window: self.window,
                    number: parcel.number,
                    routine,
                    answer,
                });
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Facts {
    owner: u32,
    style: u32,
    is_ansi: bool,
}

fn facts(session: &Session, handle: u32) -> Option<Facts> {
    session.windows.lock().get(handle).map(|window| Facts {
        owner: window.thread,
        style: window.style,
        is_ansi: window.is_ansi,
    })
}

pub(crate) fn call_procedure(
    session: &Session,
    handle: u32,
    message: &Message,
    is_ansi: bool,
    procedure: u64,
) -> u64 {
    let procedure = session.windows.lock().procedures.behind(procedure);
    let (Some(facts), Some(procedure), Ok(dispatcher)) = (
        facts(session, handle),
        procedure,
        session.client_dispatcher(),
    ) else {
        return 0;
    };
    let mut parcel = Parcel::capture(message, is_ansi, facts.style, procedure.is_ansi);
    let route = (procedure.address, dispatcher);
    let (answer, bytes) = run(session, handle, &parcel, procedure.is_ansi, route);
    parcel.absorb(answer, &bytes, procedure.is_ansi);
    parcel.hand_back(answer)
}

fn deliver(session: &Session, handle: u32, parcel: &mut Parcel) -> u64 {
    let Some((procedure, is_ansi)) = session
        .windows
        .lock()
        .get(handle)
        .map(|window| (window.procedure, window.is_ansi))
    else {
        return 0;
    };
    let route = match session.client_dispatcher() {
        Ok(dispatcher) if procedure != 0 => (procedure, dispatcher),
        Ok(_) => return 0,
        Err(status) => {
            tracing::error!(%status, "no routine to call windows through");
            return 0;
        }
    };
    tracing::trace!(
        window = format_args!("{handle:#x}"),
        number = format_args!("{:#x}", parcel.number),
        "call window"
    );
    hooks::around_window(session, hooks::CALL_WINDOW, |route| {
        run(session, handle, parcel, is_ansi, route);
    });
    let (answer, bytes) = run(session, handle, parcel, is_ansi, route);
    parcel.absorb(answer, &bytes, is_ansi);
    hooks::around_window(session, hooks::CALL_WINDOW_RETURN, |route| {
        let _ = client_field(client_info::ANSWER).write(answer);
        run(session, handle, parcel, is_ansi, route);
    });
    answer
}

fn run(
    session: &Session,
    handle: u32,
    parcel: &Parcel,
    is_ansi: bool,
    route: (u64, u64),
) -> (u64, Vec<u8>) {
    const OUTPUT_LIMIT: usize = 0x100_0000;
    const LEN_AT: usize = 1;
    const ADDRESS_AT: usize = 2;
    let Some(window) = session
        .windows
        .lock()
        .get(handle)
        .map(|window| session.desktop.address() + window.at as u64)
    else {
        return (0, Vec::new());
    };
    let (procedure, dispatcher) = route;
    let block = parcel.block(Call {
        window,
        procedure,
        dispatcher,
        is_ansi,
    });
    let callback_field = client_field::<[u64; 3]>(client_info::CALLBACK_WINDOW);
    let outer = callback_field.read().unwrap_or_default();
    let _ = callback_field.write([handle.into(), window, 0]);
    let called = call_user(block.callback, block.bytes.len(), |at| block.at(at));
    let _ = callback_field.write(outer);
    let answer = match called {
        Ok(answer) => answer,
        Err(status) => {
            tracing::debug!(%status, number = parcel.number, "window procedure failed");
            return (0, Vec::new());
        }
    };
    let words = answer.as_chunks().0;
    let word = |index: usize| words.get(index).map_or(0, |word| u64::from_le_bytes(*word));
    let mut bytes = vec![0; (word(LEN_AT) as u32 as usize).min(OUTPUT_LIMIT)];
    if !bytes.is_empty() && copy_in(word(ADDRESS_AT), &mut bytes).is_err() {
        bytes.clear();
    }
    (word(0), bytes)
}

pub(crate) fn call_through(
    session: &Session,
    handle: u32,
    message: &Message,
    route: (u64, u64),
) -> u64 {
    let Some(facts) = facts(session, handle) else {
        return 0;
    };
    let parcel = Parcel::capture(message, facts.is_ansi, facts.style, facts.is_ansi);
    run(session, handle, &parcel, facts.is_ansi, route).0
}

pub(crate) fn call_window(
    session: &Session,
    handle: u32,
    number: u32,
    wide: u64,
    long: u64,
) -> u64 {
    deliver(session, handle, &mut Parcel::words(number, wide, long))
}

pub(crate) fn send_structure<T: Plain + Copy>(
    session: &Session,
    handle: u32,
    number: u32,
    wide: u64,
    value: T,
) -> (u64, T) {
    let mut parcel = Parcel::structure(number, wide, &value);
    let answer = send_parcel(session, handle, &mut parcel);
    (answer, parcel.into_structure().unwrap_or(value))
}

pub(crate) fn send(session: &Session, handle: u32, number: u32, wide: u64, long: u64) -> u64 {
    send_parcel(session, handle, &mut Parcel::words(number, wide, long))
}

pub(crate) fn send_parcel(session: &Session, handle: u32, parcel: &mut Parcel) -> u64 {
    send_until(session, handle, parcel, Deadline::Never).unwrap_or(0)
}

fn send_until(
    session: &Session,
    handle: u32,
    parcel: &mut Parcel,
    deadline: Deadline,
) -> Option<u64> {
    let owner = facts(session, handle)?.owner;
    let current = current_thread_id();
    if owner == current {
        return Some(deliver(session, handle, parcel));
    }
    let receiver = session.threads.get(owner)?;
    let sender = session.threads.get(current)?;
    let reply = Reply::default();
    let then = Then::Answer(sender.clone(), reply.clone());
    receiver.queue.accept(Sent {
        window: handle,
        parcel: parcel.clone(),
        from: current,
        time: milliseconds(),
        then,
    });
    loop {
        if let Some((answer, returned)) = reply.lock().take() {
            *parcel = returned;
            sender.queue.wake_for_news();
            return Some(answer);
        }
        sender.queue.dispatch_sent(session);
        session.threads.get(owner)?;
        let is_over =
            matches!(deadline, Deadline::Monotonic(end) if end <= monotonic_nanoseconds());
        if reply.lock().is_none()
            && (is_over || wait_with_event(&[], &sender.queue.wake, deadline).is_err())
        {
            return None;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Manner {
    Wait,
    WaitUntil(Deadline),
    Notify,
    Queue,
    Call(Routine),
}

pub(crate) fn send_from_program(
    session: &Session,
    handle: u32,
    message: &Message,
    is_ansi: bool,
    manner: Manner,
) -> Option<u64> {
    const MUCH_TEXT: u64 = 0x1000;
    let facts = facts(session, handle)?;
    let mut message = *message;
    if message.number == WM_GETTEXTLENGTH && is_ansi != facts.is_ansi {
        let len = send(session, handle, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut parcel = Parcel::text_request(len + 1);
        send_parcel(session, handle, &mut parcel);
        return Some(text_len(&parcel.into_text(), is_ansi));
    }
    if message.number == WM_GETTEXT && message.wide > MUCH_TEXT {
        let len = send(session, handle, WM_GETTEXTLENGTH, 0, 0);
        message.wide = message.wide.min(len + 1);
    }
    let mut parcel = Parcel::capture(&message, is_ansi, facts.style, facts.is_ansi);
    let is_own = facts.owner == current_thread_id();
    let deadline = match manner {
        Manner::WaitUntil(deadline) => deadline,
        Manner::Queue => {
            return post_sent(session, handle, facts.owner, parcel, Then::Nothing);
        }
        Manner::Notify if !is_own => {
            return post_sent(session, handle, facts.owner, parcel, Then::Nothing);
        }
        Manner::Call(routine) if !is_own => {
            let then = Then::Call(threads::current(session).ok()?, routine);
            return post_sent(session, handle, facts.owner, parcel, then);
        }
        Manner::Wait | Manner::Notify | Manner::Call(_) => Deadline::Never,
    };
    let answer = send_until(session, handle, &mut parcel, deadline)?;
    let answer = parcel.hand_back(answer);
    if let Manner::Call(routine) = manner {
        Answered {
            window: handle,
            number: message.number,
            routine,
            answer,
        }
        .tell();
    }
    Some(answer)
}

pub(crate) fn notify(session: &Session, handle: u32, parcel: Parcel) {
    if let Some(facts) = facts(session, handle) {
        post_sent(session, handle, facts.owner, parcel, Then::Nothing);
    }
}

fn post_sent(
    session: &Session,
    window: u32,
    owner: u32,
    parcel: Parcel,
    then: Then,
) -> Option<u64> {
    session.threads.get(owner)?.queue.accept(Sent {
        window,
        parcel,
        from: current_thread_id(),
        time: milliseconds(),
        then,
    });
    Some(1)
}

pub(crate) fn post(session: &Session, handle: u32, number: u32, wide: u64, long: u64) -> bool {
    let owner = match handle {
        0 => Some(current_thread_id()),
        handle => facts(session, handle).map(|facts| facts.owner),
    };
    let Some(thread) = owner.and_then(|owner| session.threads.get(owner)) else {
        return false;
    };
    thread.queue.post(Message::new(handle, number, wide, long));
    true
}
