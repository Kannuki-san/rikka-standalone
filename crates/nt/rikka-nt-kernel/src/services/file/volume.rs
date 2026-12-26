use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus};

use super::super::arguments::Reply;
use super::super::fields::Fields;
use crate::cpu::User;
use crate::drives::Medium;
use crate::files::{Attributes, File, FileKind, refused};
use crate::session::Session;
use crate::text::to_utf16_bytes;

use super::{BLOCK_LEN, SECTOR_LEN, file_object, finish};

pub(in crate::services) fn set_volume(handle: Handle, block: User<IoStatusBlock>) -> Reply {
    file_object(handle)?.expect::<File>()?;
    finish(block, NtStatus::ACCESS_DENIED, 0)
}

pub(super) const DEVICE_DISK: u32 = 0x07;
const DEVICE_NAMED_PIPE: u32 = 0x11;
const DEVICE_NULL: u32 = 0x15;

const DEVICE_CD_ROM: u32 = 0x02;
const LONGEST_NAME: u32 = 255;

const VOLUME: u32 = 1;
const SIZE: u32 = 3;
const DEVICE: u32 = 4;
const FILE_SYSTEM: u32 = 5;
const FULL_SIZE: u32 = 7;
const SECTOR_SIZE: u32 = 11;
const SECTORS_ARE_ALIGNED: u32 = 0x3;
const FILE_SYSTEM_FLAGS: u32 = 0x2 | 0x4 | 0x8 | 0x10 | 0x40 | 0x80 | 0x400 | 0x4_0000 | 0x40_0000;

pub(in crate::services) fn query_volume(
    handle: Handle,
    block: User<IoStatusBlock>,
    to: User<u8>,
    len: u32,
    class: u32,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    if let Some(device) = file.device()
        && device.drive().is_none()
    {
        if class != DEVICE {
            return Err(NtStatus::INVALID_DEVICE_REQUEST);
        }
        let (status, written) = Fields::default()
            .half(device.kind())
            .half(0)
            .reply_partly(to, len)?;
        return finish(block, status, written as u64);
    }
    let (path, kind, drive) = match file.device().and_then(|device| device.drive()) {
        Some(drive) => (drive.root().to_owned(), FileKind::Directory, drive.clone()),
        None => {
            let disk = file.disk()?;
            let path = disk.path();
            let drive = Session::current().drives.place_of(&path).drive;
            (path, disk.kind(), drive)
        }
    };
    let sizes = || match file.disk() {
        Ok(disk) => rustix::fs::fstatvfs(disk).map_err(refused),
        Err(_) => rustix::fs::statvfs(&path).map_err(refused),
    };
    let sectors = BLOCK_LEN as u32 / SECTOR_LEN;
    let fields = match class {
        DEVICE => {
            let device = match kind {
                FileKind::Data | FileKind::Directory => DEVICE_DISK,
                FileKind::Pipe | FileKind::Terminal => DEVICE_NAMED_PIPE,
                FileKind::Null => DEVICE_NULL,
            };
            const IS_REMOVABLE: u32 = 1;
            const IS_READ_ONLY: u32 = 2;
            const IS_REMOTE: u32 = 0x10;
            let (device, traits) = match drive.medium {
                _ if device != DEVICE_DISK => (device, 0),
                Medium::Fixed => (device, 0),
                Medium::Removable => (device, IS_REMOVABLE),
                Medium::Optical => (DEVICE_CD_ROM, IS_REMOVABLE | IS_READ_ONLY),
                Medium::Remote => (device, IS_REMOTE),
            };
            Fields::default().half(device).half(traits)
        }
        VOLUME => {
            let attributes = Attributes::of_target(&path)?;
            let label = to_utf16_bytes(&drive.label);
            Fields::default()
                .word(attributes.created as u64)
                .half(drive.volume.serial())
                .half(label.len() as u32)
                .byte(1)
                .byte(0)
                .bytes(&label)
        }
        SIZE => {
            let sizes = sizes()?;
            Fields::default()
                .word(sizes.f_blocks * sizes.f_frsize / BLOCK_LEN)
                .word(sizes.f_bavail * sizes.f_frsize / BLOCK_LEN)
                .half(sectors)
                .half(SECTOR_LEN)
        }
        FULL_SIZE => {
            let sizes = sizes()?;
            Fields::default()
                .word(sizes.f_blocks * sizes.f_frsize / BLOCK_LEN)
                .word(sizes.f_bavail * sizes.f_frsize / BLOCK_LEN)
                .word(sizes.f_bfree * sizes.f_frsize / BLOCK_LEN)
                .half(sectors)
                .half(SECTOR_LEN)
        }
        SECTOR_SIZE => {
            let block = BLOCK_LEN as u32;
            Fields::default()
                .half(SECTOR_LEN)
                .half(block)
                .half(block)
                .half(block)
                .half(SECTORS_ARE_ALIGNED)
                .half(0)
                .half(0)
        }
        FILE_SYSTEM => {
            let name = to_utf16_bytes(&drive.file_system);
            Fields::default()
                .half(FILE_SYSTEM_FLAGS)
                .half(LONGEST_NAME)
                .half(name.len() as u32)
                .bytes(&name)
        }
        class => {
            tracing::warn!(class, "unknown volume information");
            return Err(NtStatus::INVALID_INFO_CLASS);
        }
    };
    let (status, written) = fields.reply_partly(to, len)?;
    finish(block, status, written as u64)
}
