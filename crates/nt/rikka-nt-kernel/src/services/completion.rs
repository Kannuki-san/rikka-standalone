use std::sync::Arc;

use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus, ObjectAttributes, Plain};

use super::arguments::{DONE, Flag, Reply};
use super::fields::Fields;
use super::process::NtStatusArgument;
use super::room;
use super::sync::{create, deadline, open, wait_for};
use crate::cpu::{User, add_to};
use crate::objects::{
    Assignment, Cancellation, Deadline, Foreign, IoCompletion, Object, Packet,
    WaitCompletionPacket, WorkerFactory,
};
use crate::process::Process;
use crate::session::Session;
use crate::thread::Start;

const FACTORY_IDLE_TIMEOUT: u32 = 2;
const FACTORY_THREAD_MINIMUM: u32 = 4;
const FACTORY_THREAD_MAXIMUM: u32 = 5;
const FACTORY_CLASS_LIMIT: u32 = 15;

fn object(handle: Handle) -> Result<Arc<Object>, NtStatus> {
    Process::current().handles.get(handle)
}

pub(super) fn create_port(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    _concurrency: u32,
) -> Reply {
    create(handle, access, attributes, |_| {
        Ok(Object::IoCompletion(IoCompletion::default()))
    })
}

pub(super) fn post(
    port: Handle,
    key: u64,
    context: u64,
    status: NtStatusArgument,
    information: u64,
) -> Reply {
    object(port)?.expect::<IoCompletion>()?.post(Packet {
        key,
        context,
        status: status.0.0.into(),
        information,
    })?;
    DONE
}

pub(super) fn post_reserved(
    port: Handle,
    reserve: Handle,
    key: u64,
    context: u64,
    status: NtStatusArgument,
    information: u64,
) -> Reply {
    if !reserve.is_null() {
        object(reserve)?;
    }
    post(port, key, context, status, information)
}

pub(super) fn open_port(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::IoCompletion(_))
    })
}

pub(super) fn query_port(
    port: Handle,
    class: u32,
    to: User<u8>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    const LEN: u32 = 4;
    match (class, len) {
        (0, LEN) => {}
        (0, _) => return Err(NtStatus::INFO_LENGTH_MISMATCH),
        _ => return Err(NtStatus::INVALID_INFO_CLASS),
    }
    room::touch(to, len.into(), 4)?;
    room::touch_len(returned)?;
    let waiting = object(port)?.expect::<IoCompletion>()?.len() as u32;
    Fields::default().half(waiting).reply(to, len, returned)
}

pub(super) fn create_reserve(
    handle: User<Handle>,
    attributes: User<ObjectAttributes>,
    kind: u32,
) -> Reply {
    const ALL_ACCESS: u32 = 0x000f_0003;
    let kind = match kind {
        0 => "UserApcReserve",
        1 => "IoCompletionReserve",
        _ => return Err(NtStatus::INVALID_PARAMETER_3),
    };
    let data = Arc::new(());
    create(handle, ALL_ACCESS, attributes, |_| {
        Ok(Object::Foreign(Foreign { kind, data }))
    })
}

pub(super) fn take_one(
    port: Handle,
    key: User<u64>,
    context: User<u64>,
    block: User<IoStatusBlock>,
    timeout: User<i64>,
) -> Reply {
    let deadline = deadline(timeout)?;
    let port = object(port)?;
    let taken = port
        .expect::<IoCompletion>()?
        .take(&Session::current().sync, 1, deadline)?;
    let Some(packet) = taken.first() else {
        return Ok(NtStatus::TIMEOUT);
    };
    key.write(packet.key)?;
    context.write(packet.context)?;
    block.write(IoStatusBlock {
        status: NtStatus(packet.status as u32),
        padding: 0,
        information: packet.information,
    })?;
    DONE
}

pub(super) fn take_several(
    port: Handle,
    to: User<Packet>,
    count: u32,
    taken_count: User<u32>,
    timeout: User<i64>,
    Flag(is_alertable): Flag,
) -> Reply {
    let mut deadline = deadline(timeout)?;
    let port = object(port)?;
    if is_alertable {
        let port = port.expect::<IoCompletion>()?;
        let waited = wait_for(&[port.waitable()], false, deadline, true)?;
        if waited != NtStatus::SUCCESS {
            taken_count.write(0)?;
            return Ok(waited);
        }
        port.put_back()?;
        deadline = Deadline::PAST;
    }
    let taken =
        port.expect::<IoCompletion>()?
            .take(&Session::current().sync, count as usize, deadline)?;
    taken_count.write(taken.len() as u32)?;
    if taken.is_empty() {
        return Ok(NtStatus::TIMEOUT);
    }
    to.write_all(&taken)?;
    DONE
}

pub(super) fn create_wait_packet(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    create(handle, access, attributes, |_| {
        Ok(Object::WaitCompletionPacket(WaitCompletionPacket::default()))
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn associate_wait_packet(
    packet: Handle,
    port: Handle,
    target: Handle,
    key: u64,
    context: u64,
    status: NtStatusArgument,
    information: u64,
    was_signaled: User<u8>,
) -> Reply {
    let process = Process::current();
    process.watchers.watch(
        object(packet)?,
        object(target)?,
        object(port)?,
        Packet {
            key,
            context,
            status: status.0.0.into(),
            information,
        },
    )?;
    if let Some(was_signaled) = was_signaled.given() {
        was_signaled.write(0)?;
    }
    DONE
}

pub(super) fn cancel_wait_packet(packet: Handle, Flag(takes_back): Flag) -> Reply {
    let device = &Session::current().sync;
    let watchers = &Process::current().watchers;
    match watchers.cancel(device, &object(packet)?, takes_back)? {
        Cancellation::Done => DONE,
        Cancellation::TooLate => Ok(NtStatus::PENDING),
        Cancellation::NothingToCancel => Err(NtStatus::CANCELLED),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_factory(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    port: Handle,
    process: Handle,
    routine: u64,
    argument: u64,
    maximum: u32,
    stack_reserve: u64,
    stack_commit: u64,
) -> Reply {
    if !super::object::process_of(process)?.is_current() {
        return Err(NtStatus::INVALID_HANDLE);
    }
    let port = object(port)?;
    let headers = Process::current().program.headers();
    let declared = |given: u64, declared: u64| (if given == 0 { declared } else { given }) as usize;
    create(handle, access, attributes, |_| {
        WorkerFactory::new(
            port,
            Start { routine, argument },
            maximum,
            declared(stack_reserve, headers.stack_reserve),
            declared(stack_commit, headers.stack_commit),
        )
        .map(Object::WorkerFactory)
    })
}

pub(super) fn set_factory(factory: Handle, class: u32, from: User<u8>, _len: u32) -> Reply {
    let object = object(factory)?;
    let Object::WorkerFactory(factory) = &*object else {
        return Err(NtStatus::OBJECT_TYPE_MISMATCH);
    };
    match class {
        FACTORY_IDLE_TIMEOUT => factory.set_idle_timeout(from.cast::<i64>().read()?),
        FACTORY_THREAD_MINIMUM => factory.limit(Some(from.cast().read()?), None)?,
        FACTORY_THREAD_MAXIMUM => factory.limit(None, Some(from.cast().read()?))?,
        0..FACTORY_CLASS_LIMIT => {
            tracing::trace!(class, "worker factory setting has no effect");
        }
        _ => return Err(NtStatus::INVALID_INFO_CLASS),
    }
    DONE
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct DeferredWork {
    message: u64,
    port: u64,
    flags: u32,
    state: u32,
}

unsafe impl Plain for DeferredWork {}

pub(super) fn wait_for_work(
    factory: Handle,
    to: User<Packet>,
    count: u32,
    taken_count: User<u32>,
    deferred: User<DeferredWork>,
) -> Reply {
    const HAS_MESSAGE: u32 = 1;
    if let Some(deferred) = deferred.given() {
        let work = deferred.read()?;
        if work.state & HAS_MESSAGE != 0 {
            super::port::send_deferred(Handle(work.port), work.flags, work.message)?;
        }
    }
    let object = object(factory)?;
    let factory = object.expect::<WorkerFactory>()?;
    match factory.wait(&Session::current().sync, count as usize)? {
        Assignment::Packets(packets) => {
            to.write_all(&packets)?;
            taken_count.write(packets.len() as u32)?;
            DONE
        }
        Assignment::Leave => {
            taken_count.write(0)?;
            Ok(NtStatus::TIMEOUT)
        }
    }
}

pub(super) fn worker_ready(factory: Handle) -> Reply {
    object(factory)?.expect::<WorkerFactory>()?.note_ready()?;
    DONE
}

pub(super) fn release_worker(factory: Handle) -> Reply {
    object(factory)?.expect::<WorkerFactory>()?.release()?;
    DONE
}

pub(super) fn shut_down_factory(factory: Handle, holders: User<u32>) -> Reply {
    let starting = object(factory)?.expect::<WorkerFactory>()?.shut_down()?;
    if let Some(holders) = holders.given() {
        add_to(holders, starting)?;
    }
    DONE
}
