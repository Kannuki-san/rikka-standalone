//! Android's way to call other processes: the kernel's binder driver, and the
//! parcels that Java and native programs exchange through it.

mod connection;
mod driver;
mod error;
mod object;
mod reader;
mod remote;
mod value;
mod writer;

use std::collections::BTreeSet;

use rikka_sync::Mutex;

pub use connection::Connection;
pub use error::{Error, Exception, Result};
pub use object::{Binder, Call, Caller, Local, Object, Stability};
pub use reader::Reader;
pub use remote::Remote;
pub use value::{
    CharSequence, Element, Nullable, ParcelFile, Parcelable, Value, from_bytes, to_bytes,
};
pub use writer::Writer;

/// Notes a call to an interface in the log.
pub fn trace(interface: &str, method: Option<&str>, caller: Caller) {
    tracing::trace!(
        target: "rikka_android::calls",
        user = caller.user,
        process = caller.process,
        "{interface}.{}",
        method.unwrap_or("?"),
    );
}

/// Notes that a program called a method nobody wrote, once for each.
pub fn note_unanswered(interface: &str, method: &str) {
    static KNOWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let name = format!("{interface}.{method}");
    if KNOWN.lock().contains(&name) {
        return;
    }
    tracing::warn!(target: "rikka_android::unanswered", "{name}");
    KNOWN.lock().insert(name);
}
