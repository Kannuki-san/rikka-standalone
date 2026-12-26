use std::collections::VecDeque;
use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{DriverFunction, driver_functions};
use rikka_nt_shared::{Mutex, Private};

use crate::events::Notice;
use crate::geometry::Rect;
use crate::session::Session;
use crate::tasks::Task;

/// What the input method does to the text at the caret, in this order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    /// How many bytes of UTF-8 go before and after the caret.
    pub removed: (u32, u32),
    /// Text that is there to stay.
    pub committed: String,
    /// Text that may change yet, in place of what there was of it before.
    pub open: String,
    /// The part of it that is being chosen, or where its caret is, in bytes.
    pub chosen: Option<(usize, usize)>,
}

/// A place programs take text at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// Whether nobody is to see or remember the text.
    pub is_secret: bool,
}

static RECEIVER: OnceLock<u64> = OnceLock::new();
static ARRIVED: Mutex<VecDeque<Composition>> = Mutex::new(VecDeque::new());

/// Has `receiver`, a `WINEVENTPROC`, called whenever something
/// [arrived](arrived).
///
/// # Errors
///
/// Fails when there is no memory for it.
pub fn receive_compositions(receiver: DriverFunction) -> Result<(), NtStatus> {
    if RECEIVER.get().is_none() {
        let address = driver_functions(&[receiver])?;
        let _ = RECEIVER.set(address[0]);
    }
    Ok(())
}

/// Takes what the input method did since the last time.
pub fn arrived() -> Vec<Composition> {
    ARRIVED.lock().drain(..).collect()
}

/// Tells the input method that the program takes text now, or no more.
pub fn attend(field: Option<Field>) {
    if let Ok(session) = Session::current() {
        session.display.attend(field);
    }
}

/// Tells the input method where the caret or the text it writes is, by the
/// left, upper, right and lower edge on the screen.
pub fn show_caret([left, top, right, bottom]: [i32; 4]) {
    let Ok(session) = Session::current() else {
        return;
    };
    let (window, origin) = {
        let windows = session.windows.lock();
        let window = windows.foreground;
        (window, windows.shown_origin(window))
    };
    if let Some(origin) = origin {
        let area = Rect {
            left,
            top,
            right,
            bottom,
        };
        session
            .display
            .show_caret(window, area.offset(origin.negated()));
    }
}

pub(crate) fn compose(window: u32, composition: Composition) {
    let _shared = Private::leave();
    ARRIVED.lock().push_back(composition);
    if let Ok(session) = Session::current() {
        crate::input::hand_over(session, window, Task::Compose);
    }
}

pub(crate) fn deliver() {
    if let Some(receiver) = RECEIVER.get() {
        Notice::of_nothing(*receiver).deliver();
    }
}
