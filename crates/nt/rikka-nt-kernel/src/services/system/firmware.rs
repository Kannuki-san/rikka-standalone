use std::fs;
use std::path::Path;

use rikka_nt_abi::memory::PAGE_SIZE;
use rikka_nt_abi::{Guid, NtStatus, UnicodeString, flags_of};

use super::memory::Usage;
use crate::cpu::User;
use crate::hardware::{Processor, fact};
use crate::objects::read_text;
use crate::power::Speed;
use crate::process::Process;
use crate::security::Token;
use crate::services::Fields;
use crate::services::arguments::{DONE, Reply};
use crate::topology::Topology;

const RAW_SMBIOS: u32 = u32::from_be_bytes(*b"RSMB");
const VERSION: [u8; 2] = [3, 4];
const NO_SERIAL: &str = "Default string";

const SYSTEM_FIRMWARE: &str = "/sys/firmware/efi";

pub(super) fn is_uefi() -> bool {
    Path::new(SYSTEM_FIRMWARE).is_dir()
}

pub(super) fn secure_boot() -> Fields {
    const VARIABLE: &str =
        "/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";
    let variable = fs::read(VARIABLE).ok();
    let is_capable = variable.is_some();
    let is_enabled = variable.is_some_and(|variable| variable.last() == Some(&1));
    Fields::default()
        .byte(is_enabled.into())
        .byte(is_capable.into())
}

pub(in crate::services) fn environment_value(
    name: User<UnicodeString>,
    vendor: User<Guid>,
    to: User<u8>,
    len: User<u32>,
    attributes: User<u32>,
) -> Reply {
    const VARIABLES: &str = "/sys/firmware/efi/efivars";
    const SYSTEM_ENVIRONMENT: u32 = 22;
    let variables = Path::new(VARIABLES);
    if !variables.is_dir() {
        return Err(NtStatus::NOT_IMPLEMENTED);
    }
    let (name, vendor) = (read_text(name)?, vendor.read()?);
    let room = len.read()?;
    let token = Process::current().acting_token();
    token
        .expect::<Token>()?
        .uses_privilege(SYSTEM_ENVIRONMENT)?;
    if name.contains(['/', '\0']) {
        return Err(NtStatus::VARIABLE_NOT_FOUND);
    }
    let contents = fs::read(variables.join(format!("{name}-{vendor}")));
    let contents = contents.map_err(|_| NtStatus::VARIABLE_NOT_FOUND)?;
    let (kept, value) = contents
        .split_first_chunk()
        .ok_or(NtStatus::VARIABLE_NOT_FOUND)?;
    len.write(value.len() as u32)?;
    if (room as usize) < value.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(value)?;
    if let Some(attributes) = attributes.given() {
        attributes.write(u32::from_le_bytes(*kept))?;
    }
    DONE
}

struct Structure {
    kind: u8,
    fields: Vec<u8>,
    texts: Vec<String>,
}

fn machine_identifier() -> [u8; 16] {
    let text = fs::read_to_string("/etc/machine-id").unwrap_or_default();
    let mut identifier = [0; 16];
    for (index, byte) in identifier.iter_mut().enumerate() {
        *byte = text
            .get(index * 2..index * 2 + 2)
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .unwrap_or_default();
    }
    identifier
}

impl Structure {
    fn new(kind: u8) -> Self {
        Self {
            kind,
            fields: Vec::new(),
            texts: Vec::new(),
        }
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        self.fields.extend(bytes);
        self
    }

    fn text(mut self, text: String) -> Self {
        self.texts.push(text);
        let number = self.texts.len() as u8;
        self.bytes(&[number])
    }

    fn write(self, handle: u16, to: &mut Vec<u8>) {
        const HEADER_LEN: usize = 4;
        to.extend([self.kind, (HEADER_LEN + self.fields.len()) as u8]);
        to.extend(handle.to_le_bytes());
        to.extend(self.fields);
        for text in &self.texts {
            to.extend(text.bytes());
            to.push(0);
        }
        if self.texts.is_empty() {
            to.push(0);
        }
        to.push(0);
    }
}

fn family_of(processor: &Processor) -> u8 {
    const UNKNOWN: u8 = 2;
    const FAMILIES: [(&str, u8); 7] = [
        ("Core(TM) i3", 0xce),
        ("Core(TM) i5", 0xcd),
        ("Core(TM) i7", 0xc6),
        ("Core(TM) i9", 0xcf),
        ("Xeon", 0xb3),
        ("Ryzen", 0x6b),
        ("EPYC", 0x6b),
    ];
    let mut families = FAMILIES.iter();
    let found = families.find(|(name, _)| processor.name.contains(name));
    found.map_or(UNKNOWN, |(_, family)| *family)
}

fn processor() -> Structure {
    const PROCESSOR: u8 = 4;
    const IS_CENTRAL: u8 = 3;
    const VOLTAGE: u8 = 0x8b;
    const CLOCK: u16 = 100;
    const IS_WORKING: u8 = 0x41;
    const UNKNOWN_SOCKET: u8 = 2;
    const HAS_64_BITS: u16 = 1 << 2;
    const HAS_CORES: u16 = 1 << 3;
    const HAS_THREADS: u16 = 1 << 4;
    const PROTECTS_DATA: u16 = 1 << 5;
    let topology = Topology::current();
    let known = Processor::current();
    let family = family_of(known);
    let speed = Speed::of(topology.hosts().first().copied().unwrap_or_default());
    let [cores, threads] = [topology.cores.len() as u32, topology.processor_count()];
    let abilities: u16 = flags_of([
        (true, HAS_64_BITS | PROTECTS_DATA),
        (cores > 1, HAS_CORES),
        (threads > cores, HAS_THREADS),
    ]);
    Structure::new(PROCESSOR)
        .text("CPU 1".to_owned())
        .bytes(&[IS_CENTRAL, family])
        .text(known.maker.clone())
        .bytes(&u64::from(std::arch::x86_64::__cpuid(1).eax).to_le_bytes())
        .text(known.name.clone())
        .bytes(&[VOLTAGE])
        .bytes(&CLOCK.to_le_bytes())
        .bytes(&(speed.highest as u16).to_le_bytes())
        .bytes(&(speed.current as u16).to_le_bytes())
        .bytes(&[IS_WORKING, UNKNOWN_SOCKET])
        .bytes(&[0xff; 6])
        .text(NO_SERIAL.to_owned())
        .text(NO_SERIAL.to_owned())
        .text(NO_SERIAL.to_owned())
        .bytes(&[cores as u8, cores as u8, threads as u8])
        .bytes(&abilities.to_le_bytes())
        .bytes(&u16::from(family).to_le_bytes())
}

fn structures() -> Vec<Structure> {
    const BIOS: u8 = 0;
    const SYSTEM: u8 = 1;
    const BOARD: u8 = 2;
    const CHASSIS: u8 = 3;
    const MEMORY_ARRAY: u8 = 16;
    const MEMORY_DEVICE: u8 = 17;
    const END: u8 = 127;
    const UNKNOWN: u8 = 2;
    const UNKNOWN_DETAIL: u8 = 1 << 2;
    const IS_MODERN: u8 = 0x05;
    const STARTS_BY_UEFI: u8 = 1 << 3;
    let firmware = IS_MODERN | if is_uefi() { STARTS_BY_UEFI } else { 0 };
    let memory = Usage::now().total * PAGE_SIZE as u64;
    let megabytes = (memory >> 20).next_multiple_of(1024);
    let chassis = fact("chassis_type").parse::<u8>().unwrap_or(3);
    vec![
        Structure::new(BIOS)
            .text(fact("bios_vendor"))
            .text(fact("bios_version"))
            .bytes(&[0, 0xf0])
            .text(fact("bios_date"))
            .bytes(&[0xff])
            .bytes(&0x0800_0000_0001_9880u64.to_le_bytes())
            .bytes(&[3, firmware, 5, 0, 0xff, 0xff]),
        Structure::new(SYSTEM)
            .text(fact("sys_vendor"))
            .text(fact("product_name"))
            .text(fact("product_version"))
            .text(NO_SERIAL.to_owned())
            .bytes(&machine_identifier())
            .bytes(&[6])
            .text(fact("product_sku"))
            .text(fact("product_family")),
        Structure::new(BOARD)
            .text(fact("board_vendor"))
            .text(fact("board_name"))
            .text(fact("board_version"))
            .text(NO_SERIAL.to_owned())
            .text(NO_SERIAL.to_owned())
            .bytes(&[1])
            .text(NO_SERIAL.to_owned())
            .bytes(&[3, 0, 10, 0]),
        Structure::new(CHASSIS)
            .text(fact("chassis_vendor"))
            .bytes(&[chassis])
            .text(fact("chassis_version"))
            .text(NO_SERIAL.to_owned())
            .text(NO_SERIAL.to_owned())
            .bytes(&[3, 3, 3, 3, 0, 0, 0, 0, 0, 1, 0, 0]),
        processor(),
        Structure::new(MEMORY_ARRAY)
            .bytes(&[3, 3, 3])
            .bytes(&((memory >> 10) as u32).to_le_bytes())
            .bytes(&[0xfe, 0xff, 1, 0]),
        Structure::new(MEMORY_DEVICE)
            .bytes(&[5, 0, 0xfe, 0xff, 64, 0, 64, 0])
            .bytes(&(megabytes.min(0x7fff) as u16).to_le_bytes())
            .bytes(&[UNKNOWN, 0])
            .text("DIMM 0".to_owned())
            .text("BANK 0".to_owned())
            .bytes(&[UNKNOWN, UNKNOWN_DETAIL, 0, 0, 0])
            .text("Memory".to_owned())
            .text(NO_SERIAL.to_owned())
            .text(NO_SERIAL.to_owned())
            .text(NO_SERIAL.to_owned())
            .bytes(&[0])
            .bytes(&(megabytes as u32).to_le_bytes())
            .bytes(&[0; 8]),
        Structure::new(END),
    ]
}

pub(crate) fn smbios() -> Vec<u8> {
    let mut tables = Vec::new();
    for (handle, structure) in (0..).zip(structures()) {
        structure.write(handle, &mut tables);
    }
    let [major, minor] = VERSION;
    let mut bytes = vec![0, major, minor, 0];
    bytes.extend((tables.len() as u32).to_le_bytes());
    bytes.extend(tables);
    bytes
}

pub(super) fn query(to: User<u8>, len: u32, returned: User<u32>) -> Reply {
    const HEADER_LEN: u32 = 0x10;
    const ENUMERATE: u32 = 0;
    const GET: u32 = 1;
    if len < HEADER_LEN {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let [provider, action, table, _] = to.cast::<[u32; 4]>().read()?;
    let bytes = match (provider, action) {
        (RAW_SMBIOS, ENUMERATE) => vec![0; 4],
        (RAW_SMBIOS, GET) => smbios(),
        (_, ENUMERATE) => Vec::new(),
        _ => return Err(NtStatus::NOT_FOUND),
    };
    let needed = HEADER_LEN + bytes.len() as u32;
    if let Some(returned) = returned.given() {
        returned.write(needed)?;
    }
    let header = Fields::default()
        .half(provider)
        .half(action)
        .half(table)
        .half(bytes.len() as u32);
    to.write_all(&header.into_bytes())?;
    if len < needed {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.byte_offset(HEADER_LEN as usize).write_all(&bytes)?;
    DONE
}
