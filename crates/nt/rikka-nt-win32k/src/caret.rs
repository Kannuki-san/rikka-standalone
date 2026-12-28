use crate::gdi::{Paint, RasterOperation, Target};
use crate::geometry::{Point, Rect};
use crate::session::Session;
use crate::windows::Area;

pub(crate) const BLINK_TIME: u32 = 530;
pub(crate) const BLINK_ROUTINE: u64 = u64::MAX;
const BLINK_TIMER: u64 = 0xffff_0001;
const INVERT_CODE: u32 = 0x0055_0009;

#[derive(Debug, Default)]
pub(crate) struct Caret {
    window: u32,
    at: Point,
    width: i32,
    height: i32,
    hidden: i32,
    is_drawn: bool,
}

impl Caret {
    pub(crate) fn place(&self) -> (u32, Rect) {
        let rect = Rect::from_size(self.at.x, self.at.y, self.width, self.height);
        (self.window, rect)
    }

    pub(crate) fn position(&self) -> Point {
        self.at
    }
}

fn flip(session: &Session) {
    let (window, rect) = session.caret.lock().place();
    if window == 0 || rect.is_empty() {
        return;
    }
    let target = Target::Window {
        handle: window,
        area: Area::Client,
    };
    let Ok(dc) = session.gdi.create_dc(target, None) else {
        return;
    };
    if let Some(canvas) = session.gdi.canvas(session, dc) {
        let operation = RasterOperation::from_code(INVERT_CODE);
        canvas.fill(session, canvas.place(rect), &Paint::Solid(0), operation);
    }
    session.gdi.remove(dc);
}

fn set_drawn(session: &Session, is_drawn: bool) {
    let flips = {
        let mut caret = session.caret.lock();
        let is_drawn = is_drawn && caret.hidden == 0;
        std::mem::replace(&mut caret.is_drawn, is_drawn) != is_drawn
    };
    if flips {
        flip(session);
    }
}

pub(crate) fn blink(session: &Session) {
    let is_drawn = session.caret.lock().is_drawn;
    set_drawn(session, !is_drawn);
}

fn owner_queue(session: &Session, act: impl FnOnce(&crate::messages::Queue, u32)) {
    let window = session.caret.lock().window;
    let owner = session
        .windows
        .lock()
        .get(window)
        .map(|window| window.thread);
    if let Some(thread) = owner.and_then(|owner| session.threads.get(owner)) {
        act(&thread.queue, window);
    }
}

pub(crate) fn create(session: &Session, window: u32, width: i32, height: i32) {
    destroy(session);
    *session.caret.lock() = Caret {
        window,
        at: Point::default(),
        width: width.max(1),
        height,
        hidden: 1,
        is_drawn: false,
    };
}

pub(crate) fn destroy(session: &Session) -> bool {
    set_drawn(session, false);
    owner_queue(session, |queue, window| {
        queue.kill_timer(window, BLINK_TIMER, true);
    });
    std::mem::take(&mut *session.caret.lock()).window != 0
}

pub(crate) fn hide(session: &Session, window: u32) -> bool {
    let is_owner = |caret: &Caret| caret.window != 0 && (window == 0 || caret.window == window);
    if !is_owner(&session.caret.lock()) {
        return false;
    }
    set_drawn(session, false);
    session.caret.lock().hidden += 1;
    true
}

pub(crate) fn show(session: &Session, window: u32) -> bool {
    let is_shown = {
        let mut caret = session.caret.lock();
        if caret.window == 0 || window != 0 && caret.window != window {
            return false;
        }
        caret.hidden = (caret.hidden - 1).max(0);
        caret.hidden == 0
    };
    if is_shown {
        set_drawn(session, true);
        owner_queue(session, |queue, window| {
            queue.set_timer(window, BLINK_TIMER, BLINK_TIME, BLINK_ROUTINE, true);
        });
    }
    true
}

pub(crate) fn move_to(session: &Session, at: Point) -> bool {
    if session.caret.lock().window == 0 {
        return false;
    }
    set_drawn(session, false);
    session.caret.lock().at = at;
    set_drawn(session, true);
    true
}
