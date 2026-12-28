use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::links::Link;
use super::tables::is_loopback;
use crate::pci::{model_of, vendor};

struct Maker {
    vendor: u16,
    name: &'static str,
    brand: &'static str,
    wired: &'static str,
    wireless: &'static str,
}

const MAKERS: [Maker; 6] = [
    Maker {
        vendor: vendor::INTEL,
        name: "Intel",
        brand: "Intel(R)",
        wired: "e1dexpress",
        wireless: "Netwtw14",
    },
    Maker {
        vendor: vendor::REALTEK,
        name: "Realtek",
        brand: "Realtek",
        wired: "rt640x64",
        wireless: "rtwlane",
    },
    Maker {
        vendor: vendor::MEDIATEK,
        name: "MediaTek, Inc.",
        brand: "MediaTek",
        wired: "NdisVirtualBus",
        wireless: "mtkwlex",
    },
    Maker {
        vendor: vendor::QUALCOMM,
        name: "Qualcomm Communications Inc.",
        brand: "Qualcomm",
        wired: "NdisVirtualBus",
        wireless: "qcwlan",
    },
    Maker {
        vendor: vendor::ATHEROS,
        name: "Qualcomm Atheros Communications Inc.",
        brand: "Qualcomm Atheros",
        wired: "L1C",
        wireless: "athr",
    },
    Maker {
        vendor: vendor::BROADCOM,
        name: "Broadcom",
        brand: "Broadcom",
        wired: "b57nd60a",
        wireless: "BCM43XX",
    },
];

const UNKNOWN: Maker = Maker {
    vendor: 0,
    name: "Microsoft",
    brand: "",
    wired: "NdisVirtualBus",
    wireless: "NdisVirtualBus",
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NetworkCard {
    pub(crate) place: [u32; 3],
    pub(crate) vendor: u16,
    pub(crate) product: u16,
    slot: String,
    is_wireless: bool,
}

impl NetworkCard {
    fn of(link: &Link) -> Option<Self> {
        let folder = Path::new("/sys/class/net").join(&link.name).join("device");
        let folder = fs::canonicalize(folder).ok()?;
        let number = |name: &str| {
            let text = fs::read_to_string(folder.join(name)).ok()?;
            u16::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
        };
        let slot = folder.file_name()?.to_str()?;
        let (_, place) = slot.split_once(':')?;
        let mut parts = place
            .split([':', '.'])
            .map(|part| u32::from_str_radix(part, 16));
        let mut part = || parts.next()?.ok();
        Some(Self {
            place: [part()?, part()?, part()?],
            vendor: number("vendor")?,
            product: number("device")?,
            slot: slot.to_owned(),
            is_wireless: link.is_wireless,
        })
    }

    fn known_maker(&self) -> &'static Maker {
        let mut makers = MAKERS.iter();
        let known = makers.find(|maker| maker.vendor == self.vendor);
        known.unwrap_or(&UNKNOWN)
    }

    pub(crate) fn maker(&self) -> &'static str {
        self.known_maker().name
    }

    pub(crate) fn service(&self) -> &'static str {
        let maker = self.known_maker();
        if self.is_wireless {
            maker.wireless
        } else {
            maker.wired
        }
    }

    fn name(&self) -> Option<String> {
        let model = model_of(&self.slot)?;
        let model = model.split('[').next()?.trim();
        let brand = self.known_maker().brand;
        Some(format!("{brand} {model}").trim_start().to_owned())
    }
}

pub(super) fn describe(links: &mut [Link]) {
    let mut seen = HashMap::<String, u32>::new();
    for link in links {
        link.card = NetworkCard::of(link);
        let name = if is_loopback(link) {
            "Software Loopback Interface 1".to_owned()
        } else {
            let sold_as = link.card.as_ref().and_then(NetworkCard::name);
            sold_as.unwrap_or_else(|| format!("{} Virtual Adapter", link.name))
        };
        let count = seen.entry(name.clone()).or_default();
        *count += 1;
        link.description = match count {
            1 => name,
            count => format!("{name} #{count}"),
        };
    }
}
