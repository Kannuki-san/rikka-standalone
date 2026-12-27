use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_machine::Machine;
use rikka_nt_ring0_abi::{
    Flat, ObjectFacts, ObjectKind, PATH_ROOM, ProcessFacts, SYSTEM_HANDLES, ThreadFacts,
    VolumeFacts,
};

use super::host::failed;
use super::pages::process_of;
use crate::memory::{Placement, Protect};
use crate::objects::Object;
use crate::process::Process;
use crate::session::Session;

const HIGHEST: usize = 0x7fff_0000_0000;

fn put(text: &str, room: &mut [u16]) -> u64 {
    let mut len = 0;
    for (to, letter) in room.iter_mut().zip(text.encode_utf16()) {
        *to = letter;
        len += 1;
    }
    len
}

pub(super) fn describe_process(machine: &Machine, id: u64, to: u64) -> Result<u64, NtStatus> {
    let process = process_of(id)?;
    let mut name = [0; 16];
    let short = process.name();
    let kept = short.len().min(name.len() - 1);
    name[..kept].copy_from_slice(&short.as_bytes()[..kept]);
    let mut facts = ProcessFacts {
        parent: process.parent.into(),
        session: process.session().into(),
        created: process.created as u64,
        peb: process.peb,
        narrow_peb: process.narrow.map_or(0, |narrow| narrow.peb),
        image_base: process.image_base,
        sequence: id,
        path_len: 0,
        name,
        path: [0; PATH_ROOM],
    };
    let path = Session::current().device_path(process.program.path());
    facts.path_len = put(&path, &mut facts.path);
    machine.write(to, facts.as_bytes()).map_err(failed)?;
    Ok(0)
}

pub(super) fn describe_thread(machine: &Machine, id: u64, to: u64) -> Result<u64, NtStatus> {
    let thread = Session::current().thread(id as u32);
    let thread = thread.ok_or(NtStatus::INVALID_CID)?;
    let facts = ThreadFacts {
        process: thread.client.process,
        teb: thread.teb,
        created: thread.created as u64,
        start: thread.start_address(),
    };
    machine.write(to, facts.as_bytes()).map_err(failed)?;
    Ok(0)
}

pub(super) fn describe_volume(machine: &Machine, number: u64, to: u64) -> Result<u64, NtStatus> {
    let drives = Session::current().drives.all();
    let drive = drives.get(number as usize);
    let drive = drive.ok_or(NtStatus::NO_SUCH_DEVICE)?;
    let mut facts = VolumeFacts {
        letter: u32::from(drive.letter).into(),
        serial: 0,
        name_len: 0,
        name: [0; 64],
    };
    facts.name_len = put(&drive.device, &mut facts.name);
    machine.write(to, facts.as_bytes()).map_err(failed)?;
    Ok(0)
}

fn kind_of(object: &Object) -> ObjectKind {
    match object {
        Object::Process(_) => ObjectKind::Process,
        Object::Thread(_) => ObjectKind::Thread,
        Object::Event(_) => ObjectKind::Event,
        Object::Semaphore(_) => ObjectKind::Semaphore,
        Object::Mutant(_) => ObjectKind::Mutant,
        Object::File(_) => ObjectKind::File,
        Object::Section(_) => ObjectKind::Section,
        Object::Key(_) => ObjectKind::Key,
        Object::Token(_) => ObjectKind::Token,
        Object::Timer(_) => ObjectKind::Timer,
        Object::Job(_) => ObjectKind::Job,
        Object::IoCompletion(_) => ObjectKind::Completion,
        _ => ObjectKind::Other,
    }
}

pub(super) fn system_handle(handle: u64) -> Handle {
    if (SYSTEM_HANDLES..Handle::CURRENT_THREAD.0).contains(&handle) {
        Handle(handle - SYSTEM_HANDLES)
    } else {
        Handle(handle)
    }
}

pub(super) fn bring_handle(
    machine: &Machine,
    [owner, handle, access, to]: [u64; 4],
) -> Result<u64, NtStatus> {
    let own = Process::current_shared();
    let owner = if owner == 0 {
        own.clone()
    } else {
        process_of(owner)?
    };
    let given = system_handle(handle);
    let object = owner.handles.get(given)?;
    let (granted, _) = owner.handles.grant(given)?;
    let wanted = object.mapping().granted(access as u32);
    if wanted & !granted != 0 {
        return Err(NtStatus::ACCESS_DENIED);
    }
    let kind = kind_of(&object);
    let mut facts = ObjectFacts {
        kind: kind as u64,
        handle: 0,
        id: Arc::as_ptr(&object) as u64,
        access: granted.into(),
        detail: 0,
        name_len: 0,
        name: [0; PATH_ROOM],
    };
    const ALL_ACCESS: u32 = 0x001f_ffff;
    let keep = || SYSTEM_HANDLES + own.handles.insert(object.clone(), ALL_ACCESS, false).0;
    match &*object {
        Object::Process(process) => facts.id = process.id().into(),
        Object::Thread(thread) => facts.id = thread.id().into(),
        Object::File(file) => {
            let of_driver = file.device().and_then(|device| device.driver_file());
            if let Some(address) = of_driver {
                facts.kind = ObjectKind::DriverFile as u64;
                facts.id = address;
            } else {
                if let Ok(disk) = file.disk() {
                    let path = Session::current().device_path(&disk.path());
                    facts.name_len = put(&path, &mut facts.name);
                }
                facts.handle = keep();
            }
        }
        Object::Key(key) => {
            facts.name_len = put(&key.key.path, &mut facts.name);
            facts.handle = keep();
        }
        Object::Event(event) => {
            facts.detail = event.wakes_one().into();
            facts.handle = keep();
        }
        _ => facts.handle = keep(),
    }
    let told = machine.write(to, facts.as_bytes()).map_err(failed);
    if told.is_err() && facts.handle != 0 {
        let _ = own.handles.close(system_handle(facts.handle));
    }
    told.map(|()| 0)
}

pub(super) fn hand_to_process([owner, kind, id, access]: [u64; 4]) -> Result<u64, NtStatus> {
    const PROCESS: u64 = ObjectKind::Process as u64;
    const THREAD: u64 = ObjectKind::Thread as u64;
    const DRIVER_FILE: u64 = ObjectKind::DriverFile as u64;
    let own = Process::current_shared();
    let object = match kind {
        PROCESS => Arc::new(Object::Process(process_of(id)?)),
        THREAD => {
            let thread = Session::current().thread(id as u32);
            Arc::new(Object::Thread(thread.ok_or(NtStatus::INVALID_CID)?))
        }
        DRIVER_FILE => return Err(NtStatus::NOT_SUPPORTED),
        _ => own.handles.get(system_handle(id))?,
    };
    if owner == 0 {
        let handle = own.handles.insert(object, access as u32, false);
        return Ok(SYSTEM_HANDLES + handle.0);
    }
    Ok(process_of(owner)?
        .handles
        .insert(object, access as u32, false)
        .0)
}

pub(super) fn call_program(
    machine: &Machine,
    [thread, routine, arguments, _]: [u64; 4],
) -> Result<u64, NtStatus> {
    use crate::thread::Apc;
    let given = machine.read_words(arguments).map_err(failed)?;
    let thread = Session::current().thread(thread as u32);
    let thread = thread.ok_or(NtStatus::INVALID_CID)?;
    thread.queue_apc(Apc::new(routine, given))?;
    Ok(0)
}

pub(super) fn read_bus(machine: &Machine, [place, to, part, _]: [u64; 4]) -> Result<u64, NtStatus> {
    let (bus, slot) = (place >> 16, place & 0xff);
    let (device, function) = (slot & 0x1f, slot >> 5);
    let (offset, len) = ((part >> 32) as usize, part as u32 as usize);
    let name = format!("0000:{bus:02x}:{device:02x}.{function}");
    let path = PathBuf::from("/sys/bus/pci/devices")
        .join(name)
        .join("config");
    let config = fs::read(path).map_err(|_| NtStatus::NO_SUCH_DEVICE)?;
    let found = config.get(offset..).unwrap_or_default();
    let found = &found[..len.min(found.len())];
    machine.write(to, found).map_err(failed)?;
    Ok(found.len() as u64)
}

pub(super) fn share_section(
    machine: &Machine,
    [handle, len_at, start]: [u64; 3],
) -> Result<u64, NtStatus> {
    let own = Process::current();
    let object = own.handles.get(system_handle(handle))?;
    let [wanted] = machine.read_words(len_at).map_err(failed)?;
    let Object::Section(section) = &*object else {
        return Err(NtStatus::OBJECT_TYPE_MISMATCH);
    };
    let bounds = crate::memory::Bounds::up_to(HIGHEST);
    let placement = Placement::Anywhere {
        bounds,
        top_down: false,
    };
    let range = section.map(
        &own.memory,
        placement,
        start,
        wanted as usize,
        Protect::READ_WRITE,
    )?;
    let len = range.len() as u64;
    let told = machine.write(len_at, &len.to_le_bytes());
    let attached = told.and_then(|()| machine.attach(range.start as u64, len));
    attached.map_err(|error| {
        let _ = own.memory.unmap(range.start, false);
        failed(error)
    })
}

pub(super) fn unshare_section(machine: &Machine, physical: u64) -> Result<u64, NtStatus> {
    let (address, _) = machine.detach(physical).map_err(failed)?;
    Process::current().memory.unmap(address as usize, false)?;
    Ok(0)
}
