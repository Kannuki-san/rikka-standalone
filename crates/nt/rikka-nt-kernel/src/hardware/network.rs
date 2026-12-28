use rikka_nt_abi::NtStatus;

use super::machine::{Description, MACHINE, NETWORK, PCI_ROOT, interface};
use super::property::{Value, key};
use super::tree::{Device, Interface, ROOT};
use crate::devices::network::{Adapter, NetworkCard, adapters};
use crate::registry::Registry;
use crate::text::to_utf16_bytes;

const VIRTUAL_MAKER: &str = "Microsoft";
const VIRTUAL_SERVICE: &str = "wintun";
const CARDS: &str =
    "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\NetworkCards";

fn hardware_id(card: &NetworkCard) -> String {
    format!("PCI\\VEN_{:04X}&DEV_{:04X}", card.vendor, card.product)
}

fn maker(adapter: &Adapter) -> &'static str {
    let card = adapter.card.as_ref();
    card.map_or(VIRTUAL_MAKER, NetworkCard::maker)
}

fn service(adapter: &Adapter) -> &'static str {
    let card = adapter.card.as_ref();
    card.map_or(VIRTUAL_SERVICE, NetworkCard::service)
}

fn driver_key(number: usize) -> String {
    format!("{}\\{number:04}", NETWORK.id.braced())
}

fn device(number: usize, adapter: &Adapter) -> Device {
    let (id, parent, hardware_id) = match &adapter.card {
        Some(card) => {
            let [bus, slot, function] = card.place;
            let hardware_id = hardware_id(card);
            let id = format!("{hardware_id}\\4&{bus:08X}&0&{:04X}", slot << 3 | function);
            (id, PCI_ROOT, hardware_id)
        }
        None => (
            format!("ROOT\\NET\\{number:04}"),
            ROOT,
            VIRTUAL_SERVICE.to_owned(),
        ),
    };
    let mut device = Description {
        id,
        parent: parent.to_owned(),
        class: NETWORK,
        name: adapter.description.clone(),
        maker: maker(adapter).to_owned(),
        service: service(adapter),
        hardware_ids: vec![hardware_id],
    }
    .device(vec![Interface::plain(interface::NETWORK)]);
    let driver = Value::text(driver_key(number));
    device.properties.set(key::DRIVER_KEY, driver);
    if let Some(card) = &adapter.card {
        let [bus, slot, function] = card.place;
        let location = format!("PCI bus {bus}, device {slot}, function {function}");
        for (key, value) in [
            (key::LOCATION, Value::text(location)),
            (key::BUS_NUMBER, Value::Number(bus)),
            (key::ADDRESS, Value::Number(slot << 16 | function)),
        ] {
            device.properties.set(key, value);
        }
    }
    device
}

pub(super) fn devices() -> Vec<Device> {
    let adapters = adapters();
    let numbered = adapters.iter().enumerate();
    numbered
        .map(|(number, adapter)| device(number, adapter))
        .collect()
}

fn describe_adapter(registry: &Registry, number: usize, adapter: &Adapter) -> Result<(), NtStatus> {
    const TEXT: u32 = 1;
    const NUMBER: u32 = 4;
    const TEXTS: u32 = 7;
    const VIRTUAL: u32 = 0x1;
    const PHYSICAL: u32 = 0x84;
    let text = |text: &str| (TEXT, to_utf16_bytes(&format!("{text}\0")));
    let texts = |text: &str| (TEXTS, to_utf16_bytes(&format!("{text}\0\0")));
    let half = |value: u32| (NUMBER, value.to_le_bytes().to_vec());
    let device = device(number, adapter);
    let identifier = adapter.identifier.braced().to_string().to_uppercase();
    let is_physical = device.parent.as_deref() == Some(PCI_ROOT);
    let characteristics = if is_physical { PHYSICAL } else { VIRTUAL };
    let path = format!("{MACHINE}\\Control\\Class\\{}", driver_key(number));
    let driver = registry.ensure(&path)?;
    for (name, (kind, data)) in [
        ("DriverDesc", text(&adapter.description)),
        ("ProviderName", text(maker(adapter))),
        ("NetCfgInstanceId", text(&identifier)),
        ("DeviceInstanceID", text(&device.id)),
        ("Characteristics", half(characteristics)),
        ("*IfType", half(adapter.kind.into())),
        ("NetLuidIndex", half(adapter.index)),
    ] {
        driver.set_value(name.to_owned(), kind, data);
    }
    let (kind, data) = text(service(adapter));
    let settings = registry.ensure(&format!("{path}\\Ndi"))?;
    settings.set_value("Service".to_owned(), kind, data);
    let linkage = registry.ensure(&format!("{path}\\Linkage"))?;
    for (name, value) in [
        ("RootDevice", identifier.clone()),
        ("Export", format!("\\Device\\{identifier}")),
        ("UpperBind", "Tcpip".to_owned()),
    ] {
        let (kind, data) = texts(&value);
        linkage.set_value(name.to_owned(), kind, data);
    }
    let connection = registry.ensure(&format!(
        "{MACHINE}\\Control\\Network\\{}\\{identifier}\\Connection",
        NETWORK.id.braced()
    ))?;
    for (name, (kind, data)) in [
        ("Name", text(&adapter.name)),
        ("PnPInstanceId", text(&device.id)),
        ("DefaultNameIndex", half(number as u32)),
    ] {
        connection.set_value(name.to_owned(), kind, data);
    }
    let card = registry.ensure(&format!("{CARDS}\\{}", number + 1))?;
    for (name, (kind, data)) in [
        ("ServiceName", text(&identifier)),
        ("Description", text(&adapter.description)),
    ] {
        card.set_value(name.to_owned(), kind, data);
    }
    Ok(())
}

pub(super) fn describe(registry: &Registry) -> Result<(), NtStatus> {
    for (number, adapter) in adapters().iter().enumerate() {
        describe_adapter(registry, number, adapter)?;
    }
    Ok(())
}
