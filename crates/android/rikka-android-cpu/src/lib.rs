//! Runs a program of Android inside this process, beside the host's own code.
//!
//! Android's C library and that of the host both keep the state of a thread
//! behind the `fs` register. Every thread of the program that calls the host
//! therefore has a twin, a sleeping thread of the host, whose state and stack
//! it borrows for as long as the call takes.

mod command;
mod frame;
mod gate;
mod launch;
mod mapping;
mod patches;
mod prepare;
mod raw;
mod signals;
mod thread;

pub use frame::{
    Closure, FaultHook, Frame, answer_foreign_calls, call_with_frame, closure_pointer,
    look_at_faults,
};
pub use gate::{GATE, HostFunction, call_guest, guest_pointer};
pub use launch::{Error, Launch};
pub use prepare::guest_symbol;
pub use signals::{is_host, signal_found_host};
pub use thread::on_thread_end;
