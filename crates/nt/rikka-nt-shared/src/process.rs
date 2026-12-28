use std::sync::atomic::{AtomicU32, Ordering};

const UNKNOWN: u32 = 0;

static ID: AtomicU32 = AtomicU32::new(UNKNOWN);

/// The number Linux knows the calling process by, asked for once.
pub fn process_id() -> u32 {
    match ID.load(Ordering::Relaxed) {
        UNKNOWN => {
            let id = std::process::id();
            ID.store(id, Ordering::Relaxed);
            id
        }
        id => id,
    }
}

pub(crate) fn after_split() {
    ID.store(UNKNOWN, Ordering::Relaxed);
}
