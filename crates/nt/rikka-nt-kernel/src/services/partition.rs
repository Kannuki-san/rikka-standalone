use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes};

use super::arguments::{DONE, Reply};
use super::sync::open;
use super::system::partition_memory;
use crate::cpu::User;
use crate::objects::{Name, Object, PARTITION};
use crate::process::Process;
use crate::session::Session;

mod class {
    pub(super) const MEMORY: u32 = 0;
    pub(super) const EVENTS: u32 = 5;
    pub(super) const SET_ATTRIBUTES: u32 = 6;
    pub(super) const CLEAR_ATTRIBUTES: u32 = 12;
    pub(super) const SET_THRESHOLDS: u32 = 13;
    pub(super) const LIST_COMMAND: u32 = 14;
}

fn is_partition(object: &Object) -> bool {
    object.kind_name() == PARTITION
}

pub(super) fn open_partition(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, is_partition)
}

fn open_events(at: User<u8>, len: u32) -> Reply {
    const LEN: u32 = 0x28;
    const ACCESS_AT: usize = 0x08;
    const EVENTS_AT: usize = 0x10;
    const EVENTS: [&str; 2] = ["HighCommitCondition", "MaximumCommitCondition"];
    if len != LEN {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let access = at.byte_offset(ACCESS_AT).cast().read()?;
    let handles = &Process::current().handles;
    let events = at.byte_offset(EVENTS_AT).cast::<Handle>();
    for (index, event) in EVENTS.into_iter().enumerate() {
        let name = Name::absolute(format!("\\KernelObjects\\{event}"));
        let event = Session::current().namespace.open(&name)?;
        events
            .at(index)
            .write(handles.insert(event, access, false))?;
    }
    DONE
}

pub(super) fn manage(
    target: Handle,
    _source: Handle,
    class: u32,
    information: User<u8>,
    len: u32,
) -> Reply {
    const CURRENT: Handle = Handle(u64::MAX);
    if target != CURRENT && !is_partition(&*Process::current().handles.get(target)?) {
        return Err(NtStatus::OBJECT_TYPE_MISMATCH);
    }
    match class {
        class::MEMORY => {
            let node = information.cast::<u32>().at(1).read()?;
            partition_memory(node).reply(information, len, User::new(0))
        }
        class::EVENTS => open_events(information, len),
        class::SET_ATTRIBUTES
        | class::CLEAR_ATTRIBUTES
        | class::SET_THRESHOLDS
        | class::LIST_COMMAND => DONE,
        class => {
            tracing::debug!(class, "unknown partition information");
            Err(NtStatus::NOT_SUPPORTED)
        }
    }
}
