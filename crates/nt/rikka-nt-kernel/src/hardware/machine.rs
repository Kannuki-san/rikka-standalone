use rikka_nt_abi::{Guid, NtStatus};

use super::card::Card;
use super::property::{Properties, Value, key};
use super::tree::{Behind, Device, Interface, ROOT, Tree};
use crate::registry::Registry;
use crate::shared_data::system_time;
use crate::text::to_utf16_bytes;

pub(super) const MACHINE: &str = "\\REGISTRY\\MACHINE\\SYSTEM\\ControlSet001";
const ACPI: &str = "ACPI_HAL\\PNP0C08\\0";
pub(super) const PCI_ROOT: &str = "ACPI\\PNP0A08\\0";
const PCI_BUS: Guid = Guid::new("c8ebdfb0-b510-11d0-80e5-00a0c92542e3");

pub(crate) mod interface {
    use rikka_nt_abi::Guid;

    pub(crate) const ADAPTER: Guid = Guid::new("5b45201d-f2f2-4f3b-85bb-30ff1f953599");
    pub(crate) const DISPLAY_DEVICE: Guid = Guid::new("1ca05180-a699-450a-9a0c-de4fbe3ddd89");
    pub(crate) const MONITOR: Guid = Guid::new("e6f07b5f-ee97-4a90-b076-33f57bf4eaa7");
    pub(crate) const KEYBOARD: Guid = Guid::new("884b96c3-56ef-11d1-bc8c-00a0c91405dd");
    pub(crate) const MOUSE: Guid = Guid::new("378de44c-56ef-11d1-bc8c-00a0c91405dd");
    pub(crate) const NETWORK: Guid = Guid::new("cac88484-7515-4c03-82e6-71a87abac361");
    pub(crate) const VOLUME: Guid = Guid::new("53f5630d-b6bf-11d0-94f2-00a0c91efb8b");
    pub(crate) const HID: Guid = Guid::new("4d1e55b2-f16f-11cf-88cb-001111000030");
    pub(crate) const CONTROLLER: Guid = Guid::new("ec87f1e3-c13b-4100-b5f7-8b84d54260cb");
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Class {
    name: &'static str,
    pub(super) id: Guid,
}

pub(super) const SYSTEM: Class = Class {
    name: "System",
    id: Guid::new("4d36e97d-e325-11ce-bfc1-08002be10318"),
};
const DISPLAY: Class = Class {
    name: "Display",
    id: Guid::new("4d36e968-e325-11ce-bfc1-08002be10318"),
};
const MONITOR: Class = Class {
    name: "Monitor",
    id: Guid::new("4d36e96e-e325-11ce-bfc1-08002be10318"),
};
const KEYBOARD: Class = Class {
    name: "Keyboard",
    id: Guid::new("4d36e96b-e325-11ce-bfc1-08002be10318"),
};
const MOUSE: Class = Class {
    name: "Mouse",
    id: Guid::new("4d36e96f-e325-11ce-bfc1-08002be10318"),
};
pub(super) const NETWORK: Class = Class {
    name: "Net",
    id: Guid::new("4d36e972-e325-11ce-bfc1-08002be10318"),
};
pub(super) const VOLUME: Class = Class {
    name: "Volume",
    id: Guid::new("71a27cdd-812a-11d0-bec7-08002be2092f"),
};
pub(super) const HID: Class = Class {
    name: "HIDClass",
    id: Guid::new("745a17a0-74d3-11d0-b6fe-00a0c90f57da"),
};
pub(super) const CONTROLLER: Class = Class {
    name: "XnaComposite",
    id: Guid::new("d61ca365-5af4-4486-998b-9db4734c6ca3"),
};

#[derive(Clone, Debug)]
pub(super) struct Description {
    pub(super) id: String,
    pub(super) parent: String,
    pub(super) class: Class,
    pub(super) name: String,
    pub(super) maker: String,
    pub(super) service: &'static str,
    pub(super) hardware_ids: Vec<String>,
}

impl Description {
    pub(super) fn device(self, interfaces: Vec<Interface>) -> Device {
        let now = Value::Time(system_time() as u64);
        let properties = Properties::default()
            .with(key::DESCRIPTION, Value::text(self.name))
            .with(key::HARDWARE_IDS, Value::Texts(self.hardware_ids))
            .with(key::SERVICE, Value::text(self.service))
            .with(key::CLASS_LABEL, Value::text(self.class.name))
            .with(key::CLASS_ID, Value::Id(self.class.id))
            .with(key::MANUFACTURER, Value::text(self.maker))
            .with(key::CONFIGURATION_FLAGS, Value::Number(0))
            .with(key::CAPABILITIES, Value::Number(0))
            .with(key::INSTALL_STATE, Value::Number(0))
            .with(key::INSTALLED, now.clone())
            .with(key::FIRST_INSTALLED, now.clone())
            .with(key::ARRIVED, now);
        Device {
            id: self.id,
            parent: Some(self.parent),
            properties,
            interfaces,
        }
    }
}

pub(super) fn plain(class: Guid) -> Interface {
    Interface {
        class,
        behind: Behind::Nothing,
    }
}

fn root() -> Device {
    Device {
        id: ROOT.to_owned(),
        parent: None,
        properties: Properties::default(),
        interfaces: Vec::new(),
    }
}

fn buses() -> [Device; 2] {
    let of = |id: &str, parent: &str, name: &str, service, hardware_id: &str| {
        Description {
            id: id.to_owned(),
            parent: parent.to_owned(),
            class: SYSTEM,
            name: name.to_owned(),
            maker: "Microsoft".to_owned(),
            service,
            hardware_ids: vec![hardware_id.to_owned()],
        }
        .device(Vec::new())
    };
    [
        of(
            ACPI,
            ROOT,
            "Microsoft ACPI-Compliant System",
            "ACPI",
            "*PNP0C08",
        ),
        of(
            PCI_ROOT,
            ACPI,
            "PCI Express Root Complex",
            "pci",
            "*PNP0A08",
        ),
    ]
}

impl Card {
    fn maker(&self) -> &str {
        self.name.split(' ').next().unwrap_or_default()
    }

    fn as_device(&self, index: usize) -> Device {
        const PCI: u32 = 5;
        let [bus, slot, function] = self.place;
        let ids = self.hardware_ids();
        let place = format!("PCI bus {bus}, device {slot}, function {function}");
        let mut device = Description {
            id: format!(
                "{}\\4&{:08X}&0&{:04X}",
                ids[0],
                0x1fc9_90d7_u32 ^ u32::from(bus),
                u16::from(slot) << 3 | u16::from(function)
            ),
            parent: PCI_ROOT.to_owned(),
            class: DISPLAY,
            name: self.name.clone(),
            maker: self.maker().to_owned(),
            service: "rikkakmd",
            hardware_ids: ids.to_vec(),
        }
        .device(vec![
            plain(interface::ADAPTER),
            plain(interface::DISPLAY_DEVICE),
        ]);
        let address = u32::from(slot) << 16 | u32::from(function);
        let version = self.driver_version_text();
        let more = [
            (key::LOCATION, Value::text(place)),
            (key::BUS_TYPE, Value::Id(PCI_BUS)),
            (key::LEGACY_BUS_TYPE, Value::Number(PCI)),
            (key::BUS_NUMBER, Value::Number(bus.into())),
            (key::ADDRESS, Value::Number(address)),
            (
                key::LOCATION_PATHS,
                Value::texts([format!(
                    "PCIROOT(0)#PCI({bus:02X}00)#PCI({slot:02X}{function:02X})"
                )]),
            ),
            (
                key::DRIVER_KEY,
                Value::text(format!("{}\\{index:04}", DISPLAY.id.braced())),
            ),
            (
                key::COMPATIBLE_IDS,
                Value::texts([
                    format!("PCI\\VEN_{:04X}&CC_030000", self.vendor),
                    "PCI\\CC_0300".to_owned(),
                ]),
            ),
            (key::DRIVER_VERSION, Value::text(version)),
            (key::DRIVER_DESCRIPTION, Value::text(&self.name)),
            (key::DRIVER_PROVIDER, Value::text(self.maker())),
            (key::DRIVER_FILE, Value::text("oem0.inf")),
            (key::DRIVER_DATE, Value::Time(system_time() as u64)),
            (key::MATCHING_ID, Value::text(&ids[0])),
        ];
        for (key, value) in more {
            device.properties.set(key, value);
        }
        device
    }

    fn describe(&self, registry: &Registry, index: usize) -> Result<(), NtStatus> {
        const TEXT: u32 = 1;
        const BINARY: u32 = 3;
        const NUMBER: u32 = 4;
        const TEXTS: u32 = 7;
        const LONG_NUMBER: u32 = 11;
        const DATE: &str = "1-1-2026";
        let path = format!(
            "{MACHINE}\\Control\\Class\\{}\\{index:04}",
            DISPLAY.id.braced()
        );
        let key = registry.ensure(&path)?;
        let text = |text: &str| (TEXT, to_utf16_bytes(&format!("{text}\0")));
        let wide_name = to_utf16_bytes(&format!("{}\0", self.name));
        let memory = self.memory.min(u32::MAX.into()) as u32;
        let values = [
            ("DriverDesc", text(&self.name)),
            ("ProviderName", text(self.maker())),
            ("DriverVersion", text(&self.driver_version_text())),
            ("DriverDate", text(DATE)),
            ("InfPath", text("oem0.inf")),
            ("MatchingDeviceId", text(&self.hardware_ids()[0])),
            (
                "HardwareInformation.AdapterString",
                (BINARY, wide_name.clone()),
            ),
            ("HardwareInformation.ChipType", (BINARY, wide_name)),
            (
                "HardwareInformation.MemorySize",
                (NUMBER, memory.to_le_bytes().to_vec()),
            ),
            (
                "HardwareInformation.qwMemorySize",
                (LONG_NUMBER, self.memory.to_le_bytes().to_vec()),
            ),
            (
                "UserModeDriverName",
                (
                    TEXTS,
                    to_utf16_bytes("rikkaumd.dll\0rikkaumd.dll\0rikkaumd.dll\0\0"),
                ),
            ),
        ];
        for (name, (kind, data)) in values {
            key.set_value(name.to_owned(), kind, data);
        }
        Ok(())
    }
}

fn monitor(card: &str) -> Device {
    Description {
        id: "DISPLAY\\RKA0001\\5&2C03A83E&0&UID256".to_owned(),
        parent: card.to_owned(),
        class: MONITOR,
        name: "Generic PnP Monitor".to_owned(),
        maker: "(Standard monitor types)".to_owned(),
        service: "monitor",
        hardware_ids: vec!["MONITOR\\RKA0001".to_owned()],
    }
    .device(vec![plain(interface::MONITOR)])
}

fn input_devices() -> [Device; 2] {
    let of = |id: &str, class, name: &str, service, interface| {
        let kind = id.rsplit_once('\\').map_or(id, |(kind, _)| kind);
        Description {
            id: id.to_owned(),
            parent: ACPI.to_owned(),
            class,
            name: name.to_owned(),
            maker: "(Standard)".to_owned(),
            service,
            hardware_ids: vec![kind.to_owned()],
        }
        .device(vec![plain(interface)])
    };
    [
        of(
            "HID\\VID_046D&PID_C31C&MI_00\\7&2B3C4D5E&0&0000",
            KEYBOARD,
            "HID Keyboard Device",
            "kbdhid",
            interface::KEYBOARD,
        ),
        of(
            "HID\\VID_046D&PID_C077&MI_00\\7&1A2B3C4D&0&0000",
            MOUSE,
            "HID-compliant mouse",
            "mouhid",
            interface::MOUSE,
        ),
    ]
}

impl Tree {
    pub(super) fn of_machine() -> Self {
        let mut devices = vec![root()];
        devices.extend(buses());
        let cards = Card::all().iter().enumerate();
        devices.extend(cards.map(|(index, card)| card.as_device(index)));
        let card = devices.last().map(|device| device.id.clone());
        devices.push(monitor(&card.unwrap_or_default()));
        devices.extend(input_devices());
        devices.extend(super::network::devices());
        Self { devices }
    }

    pub(super) fn describe(&self, registry: &Registry) -> Result<(), NtStatus> {
        for device in &self.devices {
            device.describe(registry)?;
        }
        for (index, card) in Card::all().iter().enumerate() {
            card.describe(registry, index)?;
        }
        super::network::describe(registry)
    }
}

impl Device {
    pub(crate) fn registry_path(&self) -> String {
        format!("{MACHINE}\\Enum\\{}", self.id)
    }

    pub(crate) fn driver_path(&self) -> Option<String> {
        let driver = self.properties.text(key::DRIVER_KEY)?;
        Some(format!("{MACHINE}\\Control\\Class\\{driver}"))
    }

    pub(super) fn describe(&self, registry: &Registry) -> Result<(), NtStatus> {
        const NAMES: [(super::property::PropertyKey, &str); 13] = [
            (key::DESCRIPTION, "DeviceDesc"),
            (key::HARDWARE_IDS, "HardwareID"),
            (key::COMPATIBLE_IDS, "CompatibleIDs"),
            (key::SERVICE, "Service"),
            (key::CLASS_ID, "ClassGUID"),
            (key::DRIVER_KEY, "Driver"),
            (key::CONFIGURATION_FLAGS, "ConfigFlags"),
            (key::MANUFACTURER, "Mfg"),
            (key::FRIENDLY_NAME, "FriendlyName"),
            (key::LOCATION, "LocationInformation"),
            (key::CAPABILITIES, "Capabilities"),
            (key::ADDRESS, "Address"),
            (key::BASE_CONTAINER, "ContainerID"),
        ];
        let path = self.registry_path();
        let key = registry.ensure(&path)?;
        for (property, name) in NAMES {
            if let Some(value) = self.properties.get(property) {
                let (kind, data) = value.in_registry();
                key.set_value(name.to_owned(), kind, data);
            }
        }
        registry.ensure(&format!("{path}\\Device Parameters"))?;
        Ok(())
    }
}
