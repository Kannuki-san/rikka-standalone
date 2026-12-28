use std::cell::Cell;

use rikka_nt_kernel::subsystem::Argument as _;

use super::Failure;
use super::object::Object;
use crate::driver::fields::{Address, Request, requests};
use crate::driver::immediate::resource::Resource;
use crate::driver::immediate::view::ShaderView;
use crate::driver::result;
use crate::driver::slot::Slot;

requests! {
    SetPriority {
        device: Address,
        resource: Address,
        priority: u32,
    }
}

#[derive(Clone, Copy, Debug)]
enum Watch {
    Nothing,
    Anything,
    Resource(&'static Resource),
    View(&'static ShaderView),
}

thread_local! {
    static WATCH: Cell<Watch> = const { Cell::new(Watch::Nothing) };
}

fn watch(call: impl FnOnce() -> Result<(), Failure>) -> Result<Watch, Failure> {
    WATCH.set(Watch::Anything);
    let done = call();
    let caught = WATCH.replace(Watch::Nothing);
    done.map(|()| caught)
}

pub(in crate::driver) fn set_priority(request: Request<SetPriority>) -> u32 {
    if matches!(WATCH.get(), Watch::Anything)
        && let Ok(asked) = request.read()
        && let Some(resource) = Slot::<Resource>::from_raw(asked.resource.0).get()
    {
        tracing::trace!(device = asked.device.0, asked.priority, "resource caught");
        WATCH.set(Watch::Resource(resource));
    }
    result::OK
}

pub(in crate::driver) fn catch_view(slot: Slot<ShaderView>) {
    if matches!(WATCH.get(), Watch::Anything)
        && let Some(view) = slot.get()
    {
        WATCH.set(Watch::View(view));
    }
}

pub(super) fn resource_behind(resource: u64) -> Result<&'static Resource, Failure> {
    const SET_PRIORITY: usize = 8;
    const GET_PRIORITY: usize = 9;
    let object = Object::new(resource)?;
    let priority = object.call(GET_PRIORITY, &[])?;
    let caught = watch(|| object.call(SET_PRIORITY, &[priority.into()]).map(drop))?;
    match caught {
        Watch::Resource(resource) => Ok(resource),
        _ => Err(Failure::Invalid),
    }
}

pub(super) fn view_made_by(
    make: impl FnOnce() -> Result<(), Failure>,
) -> Result<&'static ShaderView, Failure> {
    match watch(make)? {
        Watch::View(view) => Ok(view),
        _ => Err(Failure::Failed),
    }
}
