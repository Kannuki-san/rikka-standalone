use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_kernel::subsystem::{DONE, ObjectRef, Reply, User, close_handle};

const QUEUES: usize = 5;
const FIRST_QUEUES: usize = 4;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct RawQueue {
    kind: u32,
    padding: u32,
    window: u64,
    rest: [u64; 5],
}

unsafe impl rikka_nt_abi::Plain for RawQueue {}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct RawSink {
    len: u32,
    view: u32,
    queues: [RawQueue; FIRST_QUEUES],
}

unsafe impl rikka_nt_abi::Plain for RawSink {}

#[derive(Debug)]
pub(super) struct Sink {
    identifier: u64,
    view: u32,
    queues: [(u32, u64); QUEUES],
}

impl Sink {
    pub(super) fn mouse_window(&self) -> Option<u64> {
        const MOUSE: usize = 3;
        let (_, window) = self.queues[MOUSE];
        (window != 0).then_some(window)
    }
}

pub(crate) fn close_sink(sink: Handle) -> Reply {
    close_handle(sink)?;
    DONE
}

pub(crate) fn create_sink(description: User<u8>, handle: User<Handle>) -> Reply {
    const KIND: &str = "Composition";
    const ALL_ACCESS: u32 = 0x000f_0003;
    static LAST: AtomicU64 = AtomicU64::new(0x1_0000);
    let raw: RawSink = description.cast().read()?;
    if (raw.len as usize) < size_of::<RawSink>() {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let mut queues = [(0, 0); QUEUES];
    for (queue, raw) in queues.iter_mut().zip(raw.queues) {
        *queue = (raw.kind, raw.window);
    }
    if raw.len as usize >= size_of::<RawSink>() + size_of::<RawQueue>() {
        let last = description.byte_offset(size_of::<RawSink>());
        let last: RawQueue = last.cast().read()?;
        queues[FIRST_QUEUES] = (last.kind, last.window);
    }
    let sink = Sink {
        identifier: LAST.fetch_add(1, Ordering::Relaxed) + 1,
        view: raw.view,
        queues,
    };
    tracing::debug!(?sink, "sink for input");
    handle.write(ObjectRef::new(KIND, Arc::new(sink)).open(ALL_ACCESS))?;
    DONE
}

fn sink_of(handle: Handle) -> Result<Arc<Sink>, NtStatus> {
    ObjectRef::from_handle(handle)?
        .downcast::<Sink>()
        .ok_or(NtStatus::OBJECT_TYPE_MISMATCH)
}

pub(crate) fn sink_identifier(handle: Handle, to: User<u64>) -> Reply {
    to.write(sink_of(handle)?.identifier)?;
    DONE
}

pub(crate) fn sink_view(handle: Handle, to: User<u32>) -> Reply {
    to.write(sink_of(handle)?.view)?;
    DONE
}

pub(crate) fn is_sink_implicit(handle: Handle, to: User<u32>) -> Reply {
    sink_of(handle)?;
    to.write(0)?;
    DONE
}

pub(crate) fn sink_queues(handle: Handle, to: User<u32>) -> Reply {
    const LEN_WITHOUT_LAST: u32 = 0x14;
    let sink = sink_of(handle)?;
    let len = to.read()?;
    if len < LEN_WITHOUT_LAST {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let count = (len as usize / size_of::<u32>() - 1).min(QUEUES);
    for (index, (kind, _)) in sink.queues.iter().take(count).enumerate() {
        to.at(index + 1).write(*kind)?;
    }
    DONE
}
