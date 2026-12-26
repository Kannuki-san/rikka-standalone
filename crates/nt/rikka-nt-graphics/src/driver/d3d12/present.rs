use std::cell::Cell;

use rikka_nt_kernel::subsystem::User;

use super::heap::Resource;
use super::list::ListSlot;
use super::queue::CommandQueue;
use crate::composition::Shown;
use crate::driver::slot::Slot;
use crate::kmt::structures;

structures! {
    Present {
        surfaces: u64,
        surface_count: u32,
        padding: u32,
        target: u64,
        target_part: u32,
        flags: u32,
        interval: u32,
    }
    Presented {
        sources: [u32; MOST_CONTEXTS],
        targets: [u32; MOST_CONTEXTS],
        has_new_work: u32,
        picture_count: u32,
        has_interval: u32,
        interval: u32,
    }
    Contexts {
        context: u64,
        more_count: u64,
    }
}

const MOST_CONTEXTS: usize = 65;

thread_local! {
    static PRESENTING: Cell<Option<&'static CommandQueue>> = const { Cell::new(None) };
}

pub(super) fn present(
    _list: ListSlot,
    queue: Slot<CommandQueue>,
    request: User<Present>,
    to: User<Presented>,
    contexts: User<Contexts>,
    _queues: u64,
) {
    let source = request
        .read()
        .and_then(|asked| User::<u64>::new(asked.surfaces).read());
    let resource = source.ok().and_then(super::descriptor::resource_of);
    let Some(queue) = queue.get() else {
        return;
    };
    PRESENTING.set(Some(queue));
    let mut presented = Presented {
        sources: [0; MOST_CONTEXTS],
        targets: [0; MOST_CONTEXTS],
        has_new_work: 0,
        picture_count: 0,
        has_interval: 0,
        interval: 0,
    };
    presented.sources[0] = resource.map_or(0, |resource| resource.number);
    let _ = to.write(presented);
    if let Some(contexts) = contexts.given() {
        let _ = contexts.write(Contexts {
            context: queue.context,
            more_count: 0,
        });
    }
}

pub(crate) fn show(number: u32, shown: Shown) -> Option<Shown> {
    let Some(resource) = Resource::by_number(number) else {
        return Some(shown);
    };
    if let Some(queue) = PRESENTING.get() {
        queue.present(resource, shown);
    }
    None
}
