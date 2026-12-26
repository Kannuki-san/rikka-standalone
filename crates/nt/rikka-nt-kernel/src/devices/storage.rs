use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use super::{Control, Device};
use crate::drives::{Disk, Drive, Medium, Part};
use crate::io::{Progress, Request};
use crate::services::Fields;
use crate::session::Session;

const SECTOR_LEN: u64 = 512;
const DEVICE_DISK: u32 = 0x07;
const DEVICE_CD_ROM: u32 = 0x02;

mod code {
    pub(super) const GEOMETRY: u32 = 0x7_0000;
    pub(super) const PARTITION: u32 = 0x7_0048;
    pub(super) const LAYOUT: u32 = 0x7_0050;
    pub(super) const GEOMETRY_EXTENDED: u32 = 0x7_00a0;
    pub(super) const IS_WRITABLE: u32 = 0x7_0024;
    pub(super) const LEN: u32 = 0x7_405c;
    pub(super) const HOTPLUG: u32 = 0x2d_0c14;
    pub(super) const PROPERTY: u32 = 0x2d_1400;
    pub(super) const DEVICE_NUMBER: u32 = 0x2d_1080;
    pub(super) const MEDIA_TYPES: u32 = 0x2d_0c04;
    pub(super) const CHECK: u32 = 0x2d_0800;
    pub(super) const VERIFY: u32 = 0x2d_4800;
    pub(super) const EXTENTS: u32 = 0x56_0000;
    pub(super) const DEVICE_NAME: u32 = 0x4d_0008;
    pub(super) const VOLUME_NAME: u32 = 0x4d_0018;
}

mod property {
    pub(super) const DEVICE: u32 = 0;
    pub(super) const ADAPTER: u32 = 1;
    pub(super) const ALIGNMENT: u32 = 6;
    pub(super) const SEEK_PENALTY: u32 = 7;
    pub(super) const TRIM: u32 = 8;
}

fn bus(disk: &Disk) -> u32 {
    const SCSI: u32 = 1;
    const USB: u32 = 7;
    const SATA: u32 = 11;
    const NVME: u32 = 17;
    if disk.is_nvme() {
        NVME
    } else if disk.is_on_usb() {
        USB
    } else if disk.name.starts_with("sd") || disk.is_optical() {
        SATA
    } else {
        SCSI
    }
}

fn part_of(disk: &Disk) -> Part {
    let mut parts = disk.parts().into_iter();
    let wanted = disk.part.as_ref();
    parts
        .find(|part| Some(&part.name) == wanted)
        .unwrap_or_else(|| Part {
            name: disk.name.clone(),
            number: 0,
            start: 0,
            sectors: disk.sectors(),
        })
}

fn geometry(disk: &Disk) -> Fields {
    const HEADS: u64 = 255;
    const SECTORS: u64 = 63;
    const FIXED_MEDIA: u32 = 12;
    const REMOVABLE_MEDIA: u32 = 11;
    let media = if disk.is_removable() {
        REMOVABLE_MEDIA
    } else {
        FIXED_MEDIA
    };
    Fields::default()
        .word(disk.sectors() / (HEADS * SECTORS))
        .half(media)
        .half(HEADS as u32)
        .half(SECTORS as u32)
        .half(SECTOR_LEN as u32)
}

fn partition(fields: Fields, part: &Part) -> Fields {
    const LEN: usize = 0x90;
    const GPT: u32 = 1;
    const BASIC_DATA: [u8; 16] = [
        0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99,
        0xc7,
    ];
    let mut identifier = [0; 16];
    identifier[..8].copy_from_slice(&part.start.to_le_bytes());
    identifier[8..].copy_from_slice(&part.sectors.to_le_bytes());
    let described = Fields::default()
        .half(GPT)
        .word(part.start * SECTOR_LEN)
        .word(part.sectors * SECTOR_LEN)
        .half(part.number)
        .half(0)
        .bytes(&BASIC_DATA)
        .bytes(&identifier)
        .word(0)
        .until(LEN);
    fields.bytes(&described.into_bytes())
}

fn layout(disk: &Disk) -> Fields {
    const GPT: u32 = 1;
    const HEAD_LEN: usize = 0x30;
    const ROOM: u32 = 128;
    let parts = disk.parts();
    let head = Fields::default()
        .half(GPT)
        .half(parts.len() as u32)
        .word(0)
        .word(0)
        .word(0)
        .word(disk.sectors() * SECTOR_LEN)
        .half(ROOM)
        .until(HEAD_LEN);
    parts.iter().fold(head, partition)
}

fn description(disk: &Disk) -> Fields {
    const HEAD_LEN: u32 = 0x28;
    const DIRECT_ACCESS: u8 = 0;
    const OPTICAL: u8 = 5;
    let text = |name: &str| disk.text(name).unwrap_or_default();
    let maker = text("device/vendor");
    let (product, revision, serial) = (
        text("device/model"),
        disk.text("device/rev")
            .or_else(|| disk.text("device/firmware_rev"))
            .unwrap_or_default(),
        text("device/serial"),
    );
    let mut texts = Vec::new();
    let mut place = |text: &str| {
        if text.is_empty() {
            return 0;
        }
        let at = HEAD_LEN + texts.len() as u32;
        texts.extend(text.as_bytes());
        texts.push(0);
        at
    };
    let places = [&maker, &product, &revision, &serial].map(|text| place(text));
    let kind = if disk.is_optical() {
        OPTICAL
    } else {
        DIRECT_ACCESS
    };
    let head = Fields::default()
        .half(HEAD_LEN)
        .half(HEAD_LEN + texts.len() as u32)
        .byte(kind)
        .byte(0)
        .byte(disk.is_removable().into())
        .byte(1);
    places
        .into_iter()
        .fold(head, Fields::half)
        .half(bus(disk))
        .half(0)
        .until(HEAD_LEN as usize)
        .bytes(&texts)
}

fn describe(disk: &Disk, input: &[u8]) -> Result<Fields, NtStatus> {
    const EXISTS: u32 = 1;
    let word = |at: usize| {
        let bytes = input
            .get(at..at + 4)
            .and_then(|bytes| bytes.try_into().ok());
        bytes
            .map(u32::from_le_bytes)
            .ok_or(NtStatus::INVALID_PARAMETER)
    };
    let (wanted, query) = (word(0)?, word(4)?);
    let is_known = matches!(
        wanted,
        property::DEVICE
            | property::ADAPTER
            | property::ALIGNMENT
            | property::SEEK_PENALTY
            | property::TRIM
    );
    if !is_known {
        return Err(NtStatus::NOT_SUPPORTED);
    }
    if query == EXISTS {
        return Ok(Fields::default());
    }
    let flag = |is_so: bool| {
        Fields::default()
            .half(12)
            .half(12)
            .byte(is_so.into())
            .until(12)
    };
    Ok(match wanted {
        property::DEVICE => description(disk),
        property::ADAPTER => {
            const LEN: u32 = 0x20;
            const LONGEST_TRANSFER: u32 = 0x10_0000;
            const MOST_PAGES: u32 = 0x100;
            Fields::default()
                .half(LEN)
                .half(LEN)
                .half(LONGEST_TRANSFER)
                .half(MOST_PAGES)
                .half(3)
                .byte(0)
                .byte(0)
                .byte(1)
                .byte(1)
                .byte(bus(disk) as u8)
                .until(LEN as usize)
        }
        property::ALIGNMENT => {
            const LEN: u32 = 0x1c;
            let logical = disk.count("queue/logical_block_size").unwrap_or(SECTOR_LEN);
            let physical = disk
                .count("queue/physical_block_size")
                .unwrap_or(SECTOR_LEN);
            Fields::default()
                .half(LEN)
                .half(LEN)
                .half(0)
                .half(0)
                .half(logical as u32)
                .half(physical as u32)
                .half(0)
        }
        property::SEEK_PENALTY => flag(disk.count("queue/rotational") == Some(1)),
        _ => flag(disk.count("queue/discard_max_bytes").unwrap_or(0) > 0),
    })
}

fn device_kind(disk: &Disk) -> u32 {
    if disk.is_optical() {
        DEVICE_CD_ROM
    } else {
        DEVICE_DISK
    }
}

fn answer(disk: &Disk, code: u32, input: &[u8]) -> Option<Result<Fields, NtStatus>> {
    let part = || part_of(disk);
    let number = || disk.number().unwrap_or(0);
    Some(Ok(match code {
        code::GEOMETRY => geometry(disk),
        code::GEOMETRY_EXTENDED => geometry(disk).word(disk.sectors() * SECTOR_LEN),
        code::LEN => Fields::default().word(part().sectors * SECTOR_LEN),
        code::PARTITION => partition(Fields::default(), &part()),
        code::LAYOUT => layout(disk),
        code::HOTPLUG => {
            let is_removable = disk.is_removable().into();
            Fields::default()
                .half(8)
                .byte(is_removable)
                .byte(is_removable)
                .byte(disk.is_on_usb().into())
                .byte(0)
        }
        code::DEVICE_NUMBER => {
            const NONE: u32 = u32::MAX;
            let part = disk.part.as_ref().map_or(NONE, |_| part().number);
            Fields::default()
                .half(device_kind(disk))
                .half(number())
                .half(if disk.is_optical() { NONE } else { part })
        }
        code::EXTENTS => {
            let part = part();
            Fields::default()
                .half(1)
                .word(number().into())
                .word(part.start * SECTOR_LEN)
                .word(part.sectors * SECTOR_LEN)
        }
        code::MEDIA_TYPES => return Some(Err(NtStatus::NOT_SUPPORTED)),
        code::CHECK | code::VERIFY | code::IS_WRITABLE => Fields::default(),
        code::PROPERTY => return Some(describe(disk, input)),
        _ => return None,
    }))
}

fn counted(text: &str) -> Fields {
    let text = crate::text::to_utf16_bytes(text);
    Fields::default().short(text.len() as u16).bytes(&text)
}

#[derive(Debug)]
struct OpenVolume(Arc<Drive>);

pub(super) fn open_volume(device: &str) -> Option<Arc<dyn Device>> {
    let drives = &Session::current().drives;
    let drive = drives.find(|drive| drive.device.eq_ignore_ascii_case(device))?;
    Some(Arc::new(OpenVolume(drive)))
}

impl Device for OpenVolume {
    fn kind(&self) -> u32 {
        match self.0.medium {
            Medium::Optical => DEVICE_CD_ROM,
            _ => DEVICE_DISK,
        }
    }

    fn drive(&self) -> Option<&Arc<Drive>> {
        Some(&self.0)
    }

    fn control(&self, call: Control, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let session = Session::current();
        if Arc::ptr_eq(&self.0.volume, &session.volume)
            && let Some(progress) = session
                .change_journal
                .control(call.code, &call.input, request)
        {
            return progress;
        }
        let answer = answer_for(&self.0, call.code, &call.input);
        answered(answer.ok_or(NtStatus::INVALID_DEVICE_REQUEST)??, &call)
    }

    fn read(&self, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        Err(NtStatus::ACCESS_DENIED)
    }

    fn write(&self, _bytes: Vec<u8>, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        Err(NtStatus::ACCESS_DENIED)
    }
}

fn answered(bytes: Vec<u8>, call: &Control) -> Result<Progress, NtStatus> {
    let status = if bytes.len() > call.capacity {
        NtStatus::BUFFER_OVERFLOW
    } else {
        NtStatus::SUCCESS
    };
    Ok(Progress::Done { status, bytes })
}

fn answer_for(drive: &Drive, code: u32, input: &[u8]) -> Option<Result<Vec<u8>, NtStatus>> {
    let fields = match code {
        code::DEVICE_NAME => Ok(counted(&drive.device)),
        code::VOLUME_NAME => Ok(counted(&format!("\\??\\{}", drive.name))),
        code => {
            let disk = drive.disk().unwrap_or_else(|| Disk {
                name: String::new(),
                part: None,
            });
            answer(&disk, code, input)?
        }
    };
    Some(fields.map(Fields::into_bytes))
}

#[derive(Debug)]
struct OpenDisk(Disk);

pub(super) fn open(name: &str) -> Option<Result<Arc<dyn Device>, NtStatus>> {
    let number: usize = name.strip_prefix("physicaldrive")?.parse().ok()?;
    let disk = Disk::all().into_iter().nth(number);
    Some(
        disk.map(|disk| Arc::new(OpenDisk(disk)) as Arc<dyn Device>)
            .ok_or(NtStatus::OBJECT_NAME_NOT_FOUND),
    )
}

pub(super) fn open_disk(disk: &Disk) -> Arc<dyn Device> {
    Arc::new(OpenDisk(disk.clone()))
}

impl Device for OpenDisk {
    fn kind(&self) -> u32 {
        device_kind(&self.0)
    }

    fn control(&self, call: Control, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let Some(answer) = answer(&self.0, call.code, &call.input) else {
            tracing::debug!(
                code = format_args!("{:#x}", call.code),
                "unknown call of disk"
            );
            return Err(NtStatus::INVALID_DEVICE_REQUEST);
        };
        answered(answer?.into_bytes(), &call)
    }

    fn read(&self, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        Err(NtStatus::ACCESS_DENIED)
    }

    fn write(&self, _bytes: Vec<u8>, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        Err(NtStatus::ACCESS_DENIED)
    }
}
