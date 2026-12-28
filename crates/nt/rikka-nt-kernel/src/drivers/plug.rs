use rikka_nt_abi::{Guid, NtStatus};
use rikka_nt_machine::Machine;
use rikka_nt_ring0_abi::{FoundDevice, InterfaceChange, OrderKind};

use super::current;
use super::device::{bytes_of, refused};
use super::host::{self, failed};
use super::service::{SERVICES, Service};
use crate::hardware::{self, Device, Interface, Properties, Stage, key, problem};
use crate::registry::Key;
use crate::session::Session;
use crate::text::{from_utf16_bytes, to_utf16_bytes};

const DEVICES: &str = "\\Registry\\Machine\\System\\CurrentControlSet\\Enum";
const ROOT: &str = "ROOT";

fn letters(machine: &Machine, [address, len]: [u64; 2]) -> Result<String, NtStatus> {
    from_utf16_bytes(&machine.read(address, len as usize).map_err(failed)?)
}

fn text_of(key: &Key, name: &str) -> Option<String> {
    let value = key.value(name)?;
    let text = from_utf16_bytes(&value.data).ok()?;
    Some(text.trim_end_matches('\0').to_owned())
}

fn described(id: &str, parent: Option<&str>) -> Result<Device, NtStatus> {
    let registry = &Session::current().registry;
    let known = registry.open(None, &format!("{DEVICES}\\{id}"))?;
    Ok(Device {
        id: id.to_owned(),
        parent: Some(parent.unwrap_or(hardware::ROOT).to_owned()),
        properties: Properties::read_from(&known),
        interfaces: Vec::new(),
        stage: Stage::Working,
    })
}

fn add(machine: &Machine, driver: u64, device: u64, id: &str) -> Result<(), NtStatus> {
    const HEAD_LEN: u64 = 16;
    let name = to_utf16_bytes(id);
    let place = machine
        .take(HEAD_LEN as usize + name.len())
        .map_err(failed)?;
    let mut told = bytes_of(&[place + HEAD_LEN, name.len() as u64]);
    told.extend(&name);
    let added = machine
        .write(place, &told)
        .and_then(|()| machine.order(OrderKind::AddDevice, [driver, device, place]));
    machine.give_back(place);
    added.map_err(failed)?.map(drop).map_err(refused)
}

fn is_served_by(key: &Key, service: &str) -> bool {
    let known = text_of(key, "Service");
    known.is_some_and(|known| known.eq_ignore_ascii_case(service))
}

fn devices_of_root(is_wanted: impl Fn(&Key) -> bool) -> Result<Vec<String>, NtStatus> {
    let registry = &Session::current().registry;
    let mut found = Vec::new();
    let root = registry.open(None, &format!("{DEVICES}\\{ROOT}"))?;
    for kind in root.subkey_names()?.iter() {
        let Some(instances) = root.subkey(kind)? else {
            continue;
        };
        for instance in instances.subkey_names()?.iter() {
            let key = instances.subkey(instance)?;
            if key.is_some_and(|key| is_wanted(&key)) {
                found.push(format!("{ROOT}\\{kind}\\{instance}"));
            }
        }
    }
    Ok(found)
}

fn begin(driver: u64, id: &str) -> Result<(), NtStatus> {
    let hardware = &Session::current().hardware;
    let is_working = {
        let tree = hardware.tree();
        let known = tree.device(id);
        known.is_some_and(|known| known.stage == Stage::Working)
    };
    if is_working {
        return Ok(());
    }
    hardware.device_arrived(described(id, None)?);
    let begun = host::with_machine(|machine| add(machine, driver, 0, id));
    if begun.is_err() {
        hardware.device_stopped(id, problem::FAILED_START);
    }
    begun
}

fn is_of_root(id: &str) -> bool {
    let head = id.split('\\').next();
    head.is_some_and(|head| head.eq_ignore_ascii_case(ROOT))
}

pub(super) fn registered() -> Vec<(String, Option<String>)> {
    let ids = devices_of_root(|_| true).unwrap_or_default();
    let with_service = |id: String| {
        let device = described(&id, None).ok()?;
        let service = device.properties.text(key::SERVICE).map(str::to_owned);
        Some((id, service))
    };
    ids.into_iter().filter_map(with_service).collect()
}

pub(crate) fn create(id: &str, is_to_complete: bool, is_planned: bool) -> Result<String, NtStatus> {
    const MOST: usize = 10000;
    let session = Session::current();
    let path = |id: &str| format!("{DEVICES}\\{id}");
    let is_free = |id: &str| session.registry.open(None, &path(id)).is_err();
    let id = if is_to_complete {
        let numbered = (0..MOST).map(|number| format!("{ROOT}\\{id}\\{number:04}"));
        let mut free = numbered.into_iter().filter(|id| is_free(id));
        free.next().ok_or(NtStatus::INSUFFICIENT_RESOURCES)?
    } else {
        id.to_uppercase()
    };
    let stage = session.hardware.tree().device(&id).map(|known| known.stage);
    if stage.is_some_and(|stage| stage != Stage::Planned) {
        return Err(NtStatus::OBJECT_NAME_COLLISION);
    }
    session.registry.ensure(&path(&id))?;
    let mut device = described(&id, None)?;
    device.stage = if is_planned {
        Stage::Planned
    } else {
        Stage::Waiting(problem::NOT_INSTALLED)
    };
    session.hardware.device_planned(device);
    Ok(id)
}

pub(crate) fn start(id: &str) -> Result<(), NtStatus> {
    const DISABLED: u32 = 1;
    let known = Session::current().hardware.tree().device(id).cloned();
    let known = known.ok_or(NtStatus::NO_SUCH_DEVICE)?;
    if known.stage == Stage::Working || !is_of_root(id) {
        return Ok(());
    }
    let flags = Session::current()
        .registry
        .open(None, &known.registry_path())?
        .value("ConfigFlags")
        .and_then(|flags| flags.number());
    let hardware = &Session::current().hardware;
    if flags.is_some_and(|flags| flags & DISABLED != 0) {
        hardware.device_stopped(id, problem::DISABLED);
        return Ok(());
    }
    let described = described(id, None)?;
    let Some(service) = described.properties.text(key::SERVICE) else {
        hardware.device_stopped(id, problem::NOT_INSTALLED);
        return Ok(());
    };
    let service = Service::find(&format!("{SERVICES}\\{service}"))?;
    let id = id.to_owned();
    current().drive(&service, move |driver| begin(driver, &id))
}

pub(crate) fn stop(id: &str, problem: u32) -> Result<(), NtStatus> {
    let hardware = &Session::current().hardware;
    let known = hardware.tree().device(id).cloned();
    let known = known.ok_or(NtStatus::NO_SUCH_DEVICE)?;
    if !is_of_root(id) {
        return Err(NtStatus::INVALID_DEVICE_REQUEST);
    }
    if known.stage != Stage::Working {
        return Ok(());
    }
    let name = known.id.clone();
    current().within_host(move || host::with_machine(|machine| remove(machine, &name)))?;
    hardware.device_stopped(id, problem);
    let Some(service) = known.properties.text(key::SERVICE) else {
        return Ok(());
    };
    let is_needed = {
        let tree = hardware.tree();
        let mut working = tree
            .devices
            .iter()
            .filter(|known| known.stage == Stage::Working);
        working.any(|known| {
            let other = known.properties.text(key::SERVICE);
            other.is_some_and(|other| other.eq_ignore_ascii_case(service))
        })
    };
    if !is_needed && let Err(status) = current().unload(&format!("{SERVICES}\\{service}")) {
        tracing::debug!(service, %status, "driver stays without devices");
    }
    Ok(())
}

pub(crate) fn uninstall(id: &str) -> Result<(), NtStatus> {
    let session = Session::current();
    let known = session.hardware.tree().device(id).cloned();
    let known = known.ok_or(NtStatus::NO_SUCH_DEVICE)?;
    stop(id, problem::NOT_INSTALLED)?;
    session.hardware.device_left(id);
    for path in [Some(known.registry_path()), known.driver_path()] {
        if let Some(path) = path
            && let Ok(key) = session.registry.open(None, &path)
        {
            session.registry.delete_tree(&key)?;
        }
    }
    Ok(())
}

fn remove(machine: &Machine, id: &str) -> Result<(), NtStatus> {
    let name = to_utf16_bytes(id);
    let place = machine.take(name.len()).map_err(failed)?;
    let removed = machine
        .write(place, &name)
        .and_then(|()| machine.order(OrderKind::RemoveDevice, [place, name.len() as u64, 0]));
    machine.give_back(place);
    removed.map_err(failed)?.map(drop).map_err(refused)
}

pub(super) fn begin_devices(service: &str, driver: u64) {
    for id in devices_of_root(|key| is_served_by(key, service)).unwrap_or_default() {
        if let Err(status) = begin(driver, &id) {
            tracing::debug!(id, %status, "device did not start");
        }
    }
}

fn enter(id: &str, hardware_ids: &str, compatible: &str) -> Result<(), NtStatus> {
    const TEXTS: u32 = 7;
    let registry = &Session::current().registry;
    let key = registry.ensure(&format!("{DEVICES}\\{id}"))?;
    for (name, texts) in [("HardwareID", hardware_ids), ("CompatibleIDs", compatible)] {
        if !texts.is_empty() && key.value(name).is_none() {
            let texts = to_utf16_bytes(&format!("{texts}\0"));
            key.set_value(name.to_owned(), TEXTS, texts);
        }
    }
    Ok(())
}

pub(super) fn found(machine: &Machine, place: u64) -> Result<u64, NtStatus> {
    const COUNT: usize = size_of::<FoundDevice>() / size_of::<u64>();
    let [device, a, b, c, d, e, f, g, h] = machine.read_words::<COUNT>(place).map_err(failed)?;
    let id = letters(machine, [a, b])?;
    let parent = letters(machine, [c, d])?;
    enter(&id, &letters(machine, [e, f])?, &letters(machine, [g, h])?)?;
    let found = described(&id, Some(&parent))?;
    let service = found.properties.text(key::SERVICE).map(str::to_owned);
    Session::current().hardware.device_arrived(found);
    let Some(service) = service else {
        tracing::info!(id, "nothing drives this device");
        return Ok(0);
    };
    let service = Service::find(&format!("{SERVICES}\\{service}"))?;
    let driver = host::with_loader(|loader| loader.driver(&service))?;
    host::with_machine(|machine| add(machine, driver, device, &id))?;
    Ok(1)
}

pub(super) fn gone(machine: &Machine, name: [u64; 2]) -> Result<u64, NtStatus> {
    let id = letters(machine, name)?;
    let hardware = &Session::current().hardware;
    if is_of_root(&id) {
        hardware.device_stopped(&id, problem::NOT_INSTALLED);
    } else {
        hardware.device_left(&id);
    }
    Ok(0)
}

pub(super) fn interface_changed(machine: &Machine, place: u64) -> Result<u64, NtStatus> {
    const COUNT: usize = size_of::<InterfaceChange>() / size_of::<u64>();
    let [a, b, _, _, first, second, is_enabled] =
        machine.read_words::<COUNT>(place).map_err(failed)?;
    let id = letters(machine, [a, b])?;
    let class = (u128::from(second) << u64::BITS | u128::from(first)).to_le_bytes();
    let interface = Interface::plain(Guid(class));
    let hardware = &Session::current().hardware;
    hardware.interface_changed(&id, interface, is_enabled != 0);
    Ok(0)
}
