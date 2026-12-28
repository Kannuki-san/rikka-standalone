use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_kernel::subsystem::{User, process_id};

pub(super) fn create(_window: u64, _input: User<u64>, number: User<u64>) -> bool {
    static LAST: AtomicU32 = AtomicU32::new(0);
    let own = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    number
        .write(u64::from(process_id()) << 32 | u64::from(own))
        .is_ok()
}
