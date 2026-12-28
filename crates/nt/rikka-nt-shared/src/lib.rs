//! What makes many processes of Linux one kernel: a heap, locks and files they
//! share, and the server they all split from.
//!
//! Every process of a session is a copy of the same one, so code, constants and
//! the heap are at the same addresses in all of them, and an object made in one
//! can be used in another as it is. Only what a process has of its own differs:
//! its statics, its numbers for files and what it maps.

mod descriptor;
mod files;
mod heap;
mod link;
mod lock;
mod process;
mod server;
mod thread;
mod worker;

pub use descriptor::{Carried, Descriptor, join as share_files, leave as leave_files, prepare};
pub use heap::{Heap, Private};
pub use lock::{
    Condvar, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard,
    WaitTimeoutResult, is_leaving, stop_others,
};
pub use process::process_id;
pub use server::{Host, Server, on_server};
pub use thread::spawn;
pub use worker::Worker;
