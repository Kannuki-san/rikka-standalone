use std::collections::VecDeque;
use std::io::Read as _;
use std::os::fd::OwnedFd;
use std::sync::{Arc, OnceLock};

use rikka_nt_kernel::subsystem::{
    DriverFunction, code_page, current_thread_id, driver_functions, find_global_atom, process_id,
};
use rikka_nt_shared::{Mutex, Private};

use crate::clipboard::exchange::{self, Given, Names};
use crate::events::Notice;
use crate::geometry::Point;
use crate::messages::{Message, post};
use crate::session::Session;
use crate::tasks::Task;
use crate::windows::STYLE_CHILD;

/// `DROPEFFECT_*`.
pub const EFFECT_COPY: u32 = 1;
pub const EFFECT_MOVE: u32 = 2;
pub const EFFECT_LINK: u32 = 4;

/// `CF_HDROP`.
pub const FILES: u32 = 15;

const TARGET_PROPERTY: &str = "OleDropTargetInterface";
const ACCEPTS_FILES: u32 = 0x10;
const WM_DROPFILES: u32 = 0x0233;

/// A picture that goes with the pointer.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: i32,
    pub height: i32,
    /// Where the pointer holds it.
    pub grip: Point,
    /// Colours already dimmed by their opacity.
    pub pixels: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct Start {
    pub(crate) types: Vec<String>,
    pub(crate) effects: u32,
    pub(crate) picture: Option<Picture>,
}

/// Who takes what is dropped on a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taker {
    /// The `IDropTarget` at an address of the program.
    Object(u64),
    /// The window itself, which only knows files.
    Window,
}

/// A window something hovers over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub window: u32,
    pub taker: Taker,
}

/// What the other side offers.
#[derive(Debug)]
pub struct Offered {
    types: Vec<String>,
    /// The effects it allows.
    pub effects: u32,
    formats: Vec<(u32, String)>,
}

/// Where the pointer is and what is held down with it, as `MK_*`.
#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub at: Point,
    pub keys: u32,
}

/// What a thread has to do for drag and drop.
#[derive(Debug)]
pub enum DragEvent {
    Entered(Target, Arc<Offered>, Position),
    Moved(Position),
    Left,
    Dropped(Position),
    /// Somebody wants what the thread offers as a type.
    Wanted(String, OwnedFd),
    /// What would become of it where the pointer is.
    Considered(u32),
    /// It was let go over somebody who takes it.
    Performed,
    /// It is over, with what became of it unless it was called off.
    Ended(Option<u32>),
}

#[derive(Debug, Default)]
struct State {
    events: VecDeque<(u32, DragEvent)>,
    offered: Option<Arc<Offered>>,
    over: Option<(Target, u32)>,
    source: Option<u32>,
}

static STATE: Mutex<State> = Mutex::new(State {
    events: VecDeque::new(),
    offered: None,
    over: None,
    source: None,
});
static RECEIVER: OnceLock<DriverFunction> = OnceLock::new();

/// Has `receiver`, a `WINEVENTPROC`, called on a thread that has something to
/// do, which [`drag_events`] tells. Every process that starts later has it.
pub fn receive_drags(receiver: DriverFunction) {
    let _ = RECEIVER.set(receiver);
}

/// Takes what the calling thread has to do.
pub fn drag_events() -> Vec<DragEvent> {
    let thread = current_thread_id();
    let mut state = STATE.lock();
    let events = std::mem::take(&mut state.events);
    let (own, others): (VecDeque<_>, VecDeque<_>) =
        events.into_iter().partition(|(owner, _)| *owner == thread);
    state.events = others;
    own.into_iter().map(|(_, event)| event).collect()
}

pub(crate) fn deliver() {
    static ADDRESS: OnceLock<u64> = OnceLock::new();
    let Some(receiver) = RECEIVER.get() else {
        return;
    };
    let address = ADDRESS.get_or_init(|| {
        let made = driver_functions(&[*receiver]);
        made.map_or(0, |addresses| addresses[0])
    });
    if *address != 0 {
        Notice::of_nothing(*address).deliver();
    }
}

fn tell(session: &Session, thread: u32, event: DragEvent) {
    {
        let mut state = STATE.lock();
        let is_motion = matches!(event, DragEvent::Moved(_));
        let last = state.events.iter().rposition(|(owner, _)| *owner == thread);
        match last {
            Some(last) if is_motion && matches!(state.events[last].1, DragEvent::Moved(_)) => {
                state.events[last].1 = event;
            }
            _ => state.events.push_back((thread, event)),
        }
    }
    if let Some(thread) = session.threads.get(thread) {
        thread.queue.post_task(Task::Drag);
    }
}

fn position(session: &Session, window: u32, at: Point) -> Position {
    let origin = session.windows.lock().shown_origin(window);
    let origin = origin.unwrap_or_default();
    Position {
        at: Point {
            x: origin.x + at.x,
            y: origin.y + at.y,
        },
        keys: crate::input::held_buttons(session) | LEFT_BUTTON,
    }
}

const LEFT_BUTTON: u32 = 1;

fn target_at(session: &Session, surface: u32, point: Point) -> Option<(Target, u32)> {
    let property = find_global_atom(TARGET_PROPERTY);
    let windows = session.windows.lock();
    let mut at = windows.window_at(surface, point, &[])?;
    loop {
        let window = windows.get(at)?;
        if window.process != process_id() {
            return None;
        }
        let object = property.and_then(|property| window.properties.get(&property));
        let taker = match object {
            Some(object) if *object != 0 => Some(Taker::Object(*object)),
            _ if window.extended_style & ACCEPTS_FILES != 0 => Some(Taker::Window),
            _ => None,
        };
        if let Some(taker) = taker {
            return Some((Target { window: at, taker }, window.thread));
        }
        if window.style & STYLE_CHILD == 0 {
            return None;
        }
        at = window.parent;
    }
}

pub(crate) fn entered(window: u32, at: Point, types: Vec<String>, effects: u32) {
    let _shared = Private::leave();
    let Ok(session) = Session::current() else {
        return;
    };
    let formats = exchange::formats_of(session, Names::of(session), &types);
    let offered = Arc::new(Offered {
        types,
        effects,
        formats,
    });
    STATE.lock().offered = Some(offered);
    moved(window, at);
}

pub(crate) fn moved(window: u32, at: Point) {
    let _shared = Private::leave();
    let Ok(session) = Session::current() else {
        return;
    };
    let position = position(session, window, at);
    crate::input::note_pointer(session, position.at);
    let over = target_at(session, window, position.at);
    let (before, offered) = {
        let mut state = STATE.lock();
        (
            std::mem::replace(&mut state.over, over),
            state.offered.clone(),
        )
    };
    if before == over {
        if let Some((_, thread)) = over {
            tell(session, thread, DragEvent::Moved(position));
        }
        return;
    }
    if let Some((_, thread)) = before {
        tell(session, thread, DragEvent::Left);
    }
    match (over, offered) {
        (Some((target, thread)), Some(offered)) => {
            tell(
                session,
                thread,
                DragEvent::Entered(target, offered, position),
            );
        }
        _ => session.display.answer_drag(0),
    }
}

fn leave(event: impl FnOnce() -> DragEvent) -> bool {
    let _shared = Private::leave();
    let over = {
        let mut state = STATE.lock();
        state.offered = None;
        state.over.take()
    };
    let (Some((_, thread)), Ok(session)) = (over, Session::current()) else {
        return false;
    };
    tell(session, thread, event());
    true
}

pub(crate) fn left() {
    leave(|| DragEvent::Left);
}

pub(crate) fn dropped() -> bool {
    leave(|| {
        let at = Session::current().map(|session| (session.input.pointer(), session));
        let (at, keys) = at.map_or_else(
            |_| (Point::default(), 0),
            |(at, session)| (at, crate::input::held_buttons(session)),
        );
        DragEvent::Dropped(Position {
            at,
            keys: keys & !LEFT_BUTTON,
        })
    })
}

fn tell_source(event: DragEvent) {
    let _shared = Private::leave();
    let source = STATE.lock().source;
    if let (Some(thread), Ok(session)) = (source, Session::current()) {
        tell(session, thread, event);
    }
}

pub(crate) fn wanted(mime: String, to: OwnedFd) {
    let _shared = Private::leave();
    tell_source(DragEvent::Wanted(mime.clone(), to));
}

pub(crate) fn considered(effect: u32) {
    tell_source(DragEvent::Considered(effect));
}

pub(crate) fn performed() {
    tell_source(DragEvent::Performed);
}

pub(crate) fn ended(effect: Option<u32>) {
    let _shared = Private::leave();
    tell_source(DragEvent::Ended(effect));
    let source = STATE.lock().source.take();
    let Ok(session) = Session::current() else {
        return;
    };
    crate::input::release_button(session);
    if let Some(thread) = source.and_then(|source| session.threads.get(source)) {
        const WM_NULL: u32 = 0;
        crate::input::release_button_of(&thread);
        thread.queue.post(Message::new(0, WM_NULL, 0, 0));
    }
}

/// Lets the pointer take something of the calling thread along, and tells
/// whether it does.
pub fn start_drag(formats: &[u32], effects: u32, picture: Option<Picture>) -> bool {
    let Ok(session) = Session::current() else {
        return false;
    };
    let is_held = crate::input::held_buttons(session) & LEFT_BUTTON != 0;
    let given = Given {
        formats,
        read: &|_| None,
    };
    let types = given.types(session, Names::of(session));
    {
        let mut state = STATE.lock();
        if state.source.is_some() || !is_held || types.is_empty() {
            return false;
        }
        state.source = Some(current_thread_id());
    }
    crate::activation::set_capture(session, 0);
    let is_started = session.display.start_drag(Start {
        types,
        effects,
        picture,
    });
    if !is_started {
        STATE.lock().source = None;
    }
    is_started
}

/// Calls off what the calling thread lets be dragged.
pub fn cancel_drag() {
    if let Ok(session) = Session::current() {
        session.display.cancel_drag();
    }
}

/// Tells the other side what a window of the calling thread would do.
pub fn answer_drag(effect: u32) {
    if let Ok(session) = Session::current() {
        session.display.answer_drag(effect);
    }
}

/// Tells the other side what became of what was dropped.
pub fn finish_drag(effect: u32) {
    if let Ok(session) = Session::current() {
        session.display.finish_drag(effect);
    }
}

/// Lets a window that only knows files have those at `memory`, a handle of
/// global memory with a `DROPFILES`.
pub fn drop_files(window: u32, memory: u64) {
    if let Ok(session) = Session::current() {
        post(session, window, WM_DROPFILES, memory, 0);
    }
}

/// A point of the screen as one of the inside of a window.
#[must_use]
pub fn inside_of(window: u32, at: Point) -> Point {
    let session = Session::current().ok();
    let origin = session.and_then(|session| {
        let windows = session.windows.lock();
        windows.get(window).map(|window| window.client.origin())
    });
    let origin = origin.unwrap_or_default();
    Point {
        x: at.x - origin.x,
        y: at.y - origin.y,
    }
}

impl Offered {
    /// The formats programs of Windows can have it as.
    pub fn formats(&self) -> impl Iterator<Item = u32> {
        self.formats.iter().map(|(format, _)| *format)
    }

    /// Reads it as a format, which waits for the other side.
    #[must_use]
    pub fn read(&self, format: u32) -> Option<Vec<u8>> {
        let session = Session::current().ok()?;
        let (_, mime) = self.formats.iter().find(|(known, _)| *known == format)?;
        let fetch = |mime: &str| {
            if !self.types.iter().any(|known| known == mime) {
                return None;
            }
            let (from, to) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()?;
            if !session.display.fetch_drag(mime.to_owned(), to) {
                return None;
            }
            let mut bytes = Vec::new();
            std::fs::File::from(from)
                .read_to_end(&mut bytes)
                .inspect_err(|error| tracing::warn!("failed to read what was dropped: {error}"))
                .ok()?;
            Some(bytes)
        };
        exchange::to_format(Names::of(session), format, mime, fetch)
    }
}

/// The bytes the desktop gets for a type, made of what `read` tells of the
/// formats a program has.
pub fn render_drag(
    formats: &[u32],
    mime: &str,
    read: &dyn Fn(u32) -> Option<Arc<Vec<u8>>>,
) -> Option<Vec<u8>> {
    let session = Session::current().ok()?;
    let given = Given { formats, read };
    given.render(session, Names::of(session), mime, code_page())
}

/// The pixels of a bitmap as those of a `DIB`.
#[must_use]
pub fn bitmap_bytes(bitmap: u64) -> Option<Vec<u8>> {
    exchange::dib_from_bitmap(Session::current().ok()?, bitmap as u32)
}

/// The number of a format of a name.
#[must_use]
pub fn clipboard_format(name: &str) -> u32 {
    let session = Session::current().ok();
    session.map_or(0, |session| session.windows.lock().atoms.add(name).into())
}
