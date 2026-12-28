use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{Argument as _, User};

use super::device::Owner;
use crate::driver::result;
use crate::driver::slot::Slot;
pub(super) use crate::fences::Fence;
use crate::kmt::structures;

structures! {
    CreateFence {
        count: u32,
        padding: u32,
        fences: u64,
    }
}

#[derive(Debug)]
pub(super) struct Known(Arc<Fence>);

pub(super) fn create(_owner: Owner, slot: Slot<Known>, request: User<CreateFence>) -> u32 {
    let found = || {
        let address = User::<u64>::new(request.read()?.fences).read()?;
        let fence = crate::fences::at_address(address).ok_or(NtStatus::NOT_FOUND)?;
        slot.put(Some(Box::new(Known(fence))))
    };
    result::of(found())
}

pub(super) fn destroy(_owner: Owner, slot: Slot<Known>) {
    slot.take();
}

pub(super) fn behind(handle: u64) -> Option<Arc<Fence>> {
    Some(Slot::<Known>::from_raw(handle).get()?.0.clone())
}
