use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{DONE, Reply, User};

use crate::adapter::AdapterDescription;

static OWNED: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Take {
    device: u32,
    padding: u32,
    kinds: u64,
    sources: u64,
    count: u32,
    more_padding: u32,
}

unsafe impl Plain for Take {}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Query {
    process: u64,
    window: u64,
    source: u32,
    adapter: [u32; 2],
    kind: u32,
}

unsafe impl Plain for Query {}

pub(crate) fn take(request: User<Take>) -> Reply {
    let asked = request.read()?;
    let kinds = User::<u32>::new(asked.kinds).given();
    match (asked.count, kinds) {
        (0, _) => OWNED.store(0, Ordering::Relaxed),
        (_, Some(kinds)) => OWNED.store(kinds.read()?, Ordering::Relaxed),
        (_, None) => {}
    }
    DONE
}

pub(crate) fn release(_process: u64) -> Reply {
    OWNED.store(0, Ordering::Relaxed);
    DONE
}

pub(crate) fn is_taken(_nothing: u64) -> bool {
    const ALONE: u32 = 2;
    OWNED.load(Ordering::Relaxed) == ALONE
}

pub(crate) fn query(request: User<Query>) -> Reply {
    let asked = request.read()?;
    request.write(Query {
        source: 0,
        adapter: AdapterDescription::IDENTIFIER,
        kind: OWNED.load(Ordering::Relaxed),
        ..asked
    })?;
    DONE
}
