use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{DriverFunction, Library, LibraryFunction};
use rikka_nt_win32k::{DragEvent, drag_events};

use crate::{source, target};

const NAME: &str = "rikkadrag.dll";

/// What `ole32.dll` leaves to this crate.
#[must_use]
pub fn drag_library() -> Library {
    let functions = function_table! { DoDragDrop => source::drag, };
    let exports = functions
        .iter()
        .zip(1..)
        .map(|(function, ordinal)| LibraryFunction {
            name: Some(function.name),
            ordinal,
            function: *function,
        });
    Library {
        name: NAME,
        exports: exports.collect(),
        imports: Vec::new(),
        version: None,
    }
}

/// The hook threads do their part of drag and drop in.
#[must_use]
pub fn drag_receiver() -> DriverFunction {
    let [receiver] = function_table! { ReceiveDrags => receive, };
    *receiver
}

fn receive(
    _hook: u64,
    _event: u32,
    _window: u64,
    _object: u32,
    _child: u32,
    _thread: u32,
    _time: u32,
) -> u32 {
    for event in drag_events() {
        match event {
            DragEvent::Entered(target, offered, position) => {
                target::enter(target, offered, position);
            }
            DragEvent::Moved(position) => target::move_to(position),
            DragEvent::Left => target::leave(),
            DragEvent::Dropped(position) => target::drop_at(position),
            DragEvent::Wanted(mime, to) => source::give(&mime, to),
            DragEvent::Considered(effect) => source::consider(effect),
            DragEvent::Performed => source::perform(),
            DragEvent::Ended(effect) => source::end(effect),
        }
    }
    0
}
