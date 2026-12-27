use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus, ObjectAttributes};
use rikka_nt_journal::reason as change;
use rustix::fs::{AtFlags, CWD, FallocateFlags};
use rustix::io::Errno;

use super::super::arguments::Reply;
use super::super::fields::Fields;
use crate::cpu::{User, copy_in};
use crate::devices::pipe;
use crate::drivers::{self, FileDeed};
use crate::files::{
    Attributes, Disk, File, FileKind, Location, entries, flag, locate, mark, missing, refused,
    streams,
};
use crate::narrow::Width;
use crate::objects::Name;
use crate::session::Session;
use crate::shared_data::UNIX_EPOCH_IN_TICKS;
use crate::text::from_utf16_bytes;

use super::volume::DEVICE_DISK;
use super::{FILE_ALL_ACCESS, MODE_OPTIONS, file_object, finish};

pub(in crate::services) fn query_extended_attributes(
    handle: Handle,
    block: User<IoStatusBlock>,
) -> Reply {
    const NONE_THERE: NtStatus = NtStatus(0xc000_0052);
    file_object(handle)?.expect::<File>()?;
    finish(block, NONE_THERE, 0)
}

pub(in crate::services) fn set_extended_attributes(
    handle: Handle,
    block: User<IoStatusBlock>,
) -> Reply {
    const NOT_SUPPORTED: NtStatus = NtStatus(0xc000_004f);
    file_object(handle)?.expect::<File>()?;
    finish(block, NOT_SUPPORTED, 0)
}

fn basic(attributes: &Attributes) -> Fields {
    Fields::default()
        .word(attributes.created as u64)
        .word(attributes.accessed as u64)
        .word(attributes.written as u64)
        .word(attributes.changed as u64)
        .half(attributes.flags)
        .half(0)
}

fn standard(fields: Fields, attributes: &Attributes, is_leaving: bool) -> Fields {
    fields
        .word(attributes.allocated)
        .word(attributes.len)
        .half(attributes.links)
        .byte(is_leaving.into())
        .byte(attributes.is_directory().into())
        .short(0)
}

fn network_open(attributes: &Attributes) -> Fields {
    Fields::default()
        .word(attributes.created as u64)
        .word(attributes.accessed as u64)
        .word(attributes.written as u64)
        .word(attributes.changed as u64)
        .word(attributes.allocated)
        .word(attributes.len)
        .half(attributes.flags)
        .half(0)
}

fn volume_path(path: &Path) -> String {
    Session::current().drives.place_of(path).path
}

fn named(fields: Fields, path: &Path) -> Fields {
    counted(fields, &volume_path(path))
}

fn counted(fields: Fields, text: &str) -> Fields {
    let units: Vec<u16> = text.encode_utf16().collect();
    let fields = fields.half(units.len() as u32 * 2);
    units.into_iter().fold(fields, Fields::short)
}

const BASIC: u32 = 4;
const STANDARD: u32 = 5;
const INTERNAL: u32 = 6;
const EXTENDED_ATTRIBUTES: u32 = 7;
const ACCESS: u32 = 8;
const NAME: u32 = 9;
const NORMALIZED_NAME: u32 = 48;
const TRACKING: u32 = 36;
const RENAME: u32 = 10;
const LINK: u32 = 11;
const DISPOSITION: u32 = 13;
const POSITION: u32 = 14;
const MODE: u32 = 16;
const ALIGNMENT: u32 = 17;
const ALL: u32 = 18;
const ALLOCATION: u32 = 19;
const END_OF_FILE: u32 = 20;
const ALTERNATE_NAME: u32 = 21;
const STREAMS: u32 = 22;
const COMPRESSION: u32 = 28;
const COMPLETION: u32 = 30;
const REPLACE_COMPLETION: u32 = 61;
const COMPLETION_NOTIFICATION: u32 = 41;
const IO_PRIORITY: u32 = 43;
const NETWORK_OPEN: u32 = 34;
const ATTRIBUTE_TAG: u32 = 35;
const HARD_LINKS: u32 = 46;
const PROCESSES: u32 = 47;
const REMOTE_DEVICE: u32 = 51;
const STANDARD_LINK: u32 = 54;
const VOLUME_NAME: u32 = 58;
const VALID_LEN: u32 = 39;
const SHORT_NAME: u32 = 40;
const REMOTE_PROTOCOL: u32 = 55;
const STORAGE_RESERVE: u32 = 74;
const IDENTIFIER: u32 = 59;
const DISPOSITION_EXTENDED: u32 = 64;
const RENAME_EXTENDED: u32 = 65;

const STAT: u32 = 68;
const STAT_LINUX: u32 = 70;
const CASE_SENSITIVITY: u32 = 71;
const LINK_EXTENDED: u32 = 72;
const STAT_BASIC: u32 = 77;

fn serial_of(path: &Path) -> u32 {
    Session::current().volume_of(path).serial()
}

fn described_streams(disk: &Disk, attributes: &Attributes) -> Fields {
    const CONTENTS: &str = "::$DATA";
    const HEADER_LEN: usize = 24;
    let mut all = Vec::new();
    if !attributes.is_directory() && !disk.is_stream() {
        all.push((CONTENTS.to_owned(), attributes.len));
    }
    if !disk.is_link() {
        all.extend(streams::list(disk));
    }
    let count = all.len();
    let mut fields = Fields::default();
    for (index, (name, len)) in all.into_iter().enumerate() {
        let units = name.encode_utf16().collect::<Vec<_>>();
        let entry_len = (HEADER_LEN + units.len() * 2).next_multiple_of(8);
        let next = if index + 1 < count {
            entry_len as u32
        } else {
            0
        };
        fields = fields
            .word(u64::from(next) | (units.len() as u64 * 2) << 32)
            .word(len)
            .word(len.next_multiple_of(8));
        fields = units.into_iter().fold(fields, Fields::short);
    }
    fields
}

fn described_links(attributes: &Attributes, path: &Path) -> Fields {
    const HEADER_LEN: usize = 8 + 24;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let units = name.encode_utf16().collect::<Vec<_>>();
    let folder = path.parent().and_then(|folder| {
        let index = Attributes::of_target(folder).ok()?.index;
        Session::current().numbers.note(index, folder);
        Some(index)
    });
    let fields = Fields::default()
        .half((HEADER_LEN + units.len() * 2) as u32)
        .half(1)
        .half(0)
        .half(0)
        .word(folder.unwrap_or(attributes.index))
        .half(units.len() as u32);
    units.into_iter().fold(fields, Fields::short)
}

fn describe(class: u32, attributes: &Attributes, serial: u32, access: u32) -> Fields {
    let fields = [
        attributes.created,
        attributes.accessed,
        attributes.written,
        attributes.changed,
    ]
    .into_iter()
    .fold(Fields::default().word(attributes.index), |fields, time| {
        fields.word(time as u64)
    })
    .word(attributes.allocated)
    .word(attributes.len)
    .half(attributes.flags)
    .half(attributes.tag)
    .half(attributes.links);
    match class {
        STAT_BASIC => fields
            .half(DEVICE_DISK)
            .half(0)
            .half(0)
            .word(serial.into())
            .word(attributes.index)
            .word(0),
        STAT_LINUX => (0..7).fold(fields.half(access), |fields, _| fields.half(0)),
        _ => fields.half(access),
    }
}

pub(in crate::services) fn query_by_name(
    name: User<ObjectAttributes>,
    block: User<IoStatusBlock>,
    to: User<u8>,
    len: u32,
    class: u32,
) -> Reply {
    let (path, attributes) = attributes_at(name)?;
    let fields = match class {
        STAT | STAT_LINUX | STAT_BASIC => {
            describe(class, &attributes, serial_of(&path), FILE_ALL_ACCESS)
        }
        CASE_SENSITIVITY => Fields::default().half(0),
        _ => return Err(NtStatus::INVALID_INFO_CLASS),
    };
    let (status, written) = fields.reply_partly(to, len)?;
    finish(block, status, written as u64)
}

pub(in crate::services) fn query_information(
    handle: Handle,
    block: User<IoStatusBlock>,
    to: User<u8>,
    len: u32,
    class: u32,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    let common = match class {
        ACCESS => Some(Fields::default().half(file.access)),
        MODE => Some(Fields::default().half(file.options & MODE_OPTIONS)),
        POSITION => Some(Fields::default().word(file.position.load(Ordering::Acquire))),
        ALIGNMENT | EXTENDED_ATTRIBUTES => Some(Fields::default().half(0)),
        COMPLETION_NOTIFICATION => Some(Fields::default().half(file.completion.modes())),
        _ => None,
    };
    let given = common.or_else(|| file.device()?.query(class));
    if let Some(fields) = given {
        let (status, written) = fields.reply_partly(to, len)?;
        return finish(block, status, written as u64);
    }
    let disk = file.disk().map_err(|_| NtStatus::INVALID_PARAMETER)?;
    if disk.is_pipe()
        && let Some(fields) = disk.query_pipe(class)
    {
        let (status, written) = fields.reply_partly(to, len)?;
        return finish(block, status, written as u64);
    }
    let attributes = disk.attributes()?;
    let path = disk.path();
    if matches!(class, INTERNAL | IDENTIFIER | ALL | STAT | STAT_BASIC) {
        Session::current().numbers.note(attributes.index, &path);
    }
    let fields = match class {
        STAT | STAT_LINUX | STAT_BASIC => {
            describe(class, &attributes, serial_of(&path), file.access)
        }
        BASIC => basic(&attributes),
        STANDARD => standard(Fields::default(), &attributes, disk.is_deleted_on_close()),
        INTERNAL => Fields::default().word(attributes.index),
        NAME | NORMALIZED_NAME => named(Fields::default(), &disk.real_path()),
        ALL => {
            let fields = standard(basic(&attributes), &attributes, disk.is_deleted_on_close())
                .word(attributes.index)
                .half(0)
                .half(file.access)
                .word(file.position.load(Ordering::Acquire))
                .half(file.options & MODE_OPTIONS)
                .half(0);
            named(fields, &path)
        }
        NETWORK_OPEN => network_open(&attributes),
        STREAMS => described_streams(disk, &attributes),
        COMPRESSION => Fields::default().word(attributes.allocated).word(0),
        PROCESSES => {
            let identity = (attributes.volume, attributes.index);
            let processes = Session::current().open_files.processes(identity);
            let count = processes.len() as u64;
            let numbers = std::iter::once(count).chain(processes);
            numbers.fold(
                Fields::default(),
                |fields, number| match Width::of_process() {
                    Width::Narrow => fields.half(number as u32),
                    Width::Wide => fields.word(number),
                },
            )
        }
        HARD_LINKS => described_links(&attributes, &path),
        STANDARD_LINK => Fields::default()
            .half(attributes.links)
            .half(attributes.links)
            .byte(disk.is_deleted_on_close().into())
            .byte(attributes.is_directory().into())
            .short(0),
        ALTERNATE_NAME => {
            let missing = NtStatus::OBJECT_NAME_NOT_FOUND;
            let (folder, name) = path.parent().zip(path.file_name()).ok_or(missing)?;
            let name = name.to_str().ok_or(missing)?;
            let volume = &Session::current().volume;
            let short = volume.names().short_name(volume.layers(), folder, name);
            counted(Fields::default(), &short.unwrap_or_else(|| name.to_owned()))
        }
        ATTRIBUTE_TAG => Fields::default()
            .half(attributes.flags)
            .half(attributes.tag),
        REMOTE_DEVICE => Fields::default().byte(0),
        VOLUME_NAME => {
            let place = Session::current().drives.place_of(&path);
            counted(Fields::default(), &place.drive.device)
        }
        REMOTE_PROTOCOL => return Err(NtStatus::INVALID_PARAMETER),
        STORAGE_RESERVE => Fields::default().word(0),
        CASE_SENSITIVITY => Fields::default().half(0),
        IDENTIFIER => Fields::default()
            .word(serial_of(&path).into())
            .word(attributes.index)
            .word(0),
        class => {
            tracing::warn!(class, "unknown file information");
            return Err(NtStatus::INVALID_INFO_CLASS);
        }
    };
    let (status, written) = fields.reply_partly(to, len)?;
    finish(block, status, written as u64)
}

#[derive(Clone, Copy, Debug)]
struct Taking {
    replaces: bool,
    is_posix: bool,
    ignores_mark: bool,
}

impl Taking {
    fn simple(from: User<u8>) -> Result<Self, NtStatus> {
        Ok(Self {
            replaces: from.read()? != 0,
            is_posix: false,
            ignores_mark: false,
        })
    }

    fn extended(from: User<u8>) -> Result<Self, NtStatus> {
        const REPLACES: u32 = 0x1;
        const IS_POSIX: u32 = 0x2;
        const IGNORES_MARK: u32 = 0x40;
        let flags = from.cast::<u32>().read()?;
        Ok(Self {
            replaces: flags & REPLACES != 0,
            is_posix: flags & IS_POSIX != 0,
            ignores_mark: flags & IGNORES_MARK != 0,
        })
    }

    fn check(self, disk: &Disk, target: &Path) -> Result<(), NtStatus> {
        let Ok(known) = Attributes::of_path(target) else {
            return Ok(());
        };
        let own = disk.attributes()?;
        let identity = (known.volume, known.index);
        if identity == (own.volume, own.index) && target != disk.path() {
            return Ok(());
        }
        if !self.replaces {
            return Err(NtStatus::OBJECT_NAME_COLLISION);
        }
        let is_kept = known.is_directory()
            || known.is_read_only() && !self.ignores_mark
            || !Session::current()
                .open_files
                .gives_up(identity, self.is_posix);
        if is_kept {
            Err(NtStatus::ACCESS_DENIED)
        } else {
            Ok(())
        }
    }
}

fn new_name(disk: &Disk, from: User<u8>) -> Result<PathBuf, NtStatus> {
    let root = from.byte_offset(8).cast::<Handle>().read()?;
    let len = from.byte_offset(16).cast::<u32>().read()?;
    let path = from_utf16_bytes(&from.byte_offset(20).read_all(len as usize)?)?;
    if root.is_null() && !path.starts_with('\\') {
        if path.is_empty() || path.contains([':', '/']) {
            return Err(NtStatus::OBJECT_NAME_INVALID);
        }
        return Ok(disk.path().with_file_name(path));
    }
    let name = Name {
        root: (!root.is_null()).then(|| file_object(root)).transpose()?,
        path,
        attributes: 0,
    };
    match locate(&name)? {
        Location::Disk { path, .. } => {
            let folder = path.parent().unwrap_or(&path);
            if !Session::current().volume.layers().exists(folder) {
                return Err(NtStatus::OBJECT_PATH_NOT_FOUND);
            }
            Ok(path)
        }
        _ => Err(NtStatus::OBJECT_NAME_INVALID),
    }
}

fn renamed(disk: &Disk, from: User<u8>, taking: Taking) -> Result<(), NtStatus> {
    if disk.is_stream() {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let mut target = new_name(disk, from)?;
    let path = disk.path();
    if let (Ok(own), Ok(there)) = (Attributes::of_path(&path), Attributes::of_path(&target))
        && (own.volume, own.index) == (there.volume, there.index)
        && path.parent() == target.parent()
    {
        let len = from.byte_offset(16).cast::<u32>().read()?;
        let asked = from_utf16_bytes(&from.byte_offset(20).read_all(len as usize)?)?;
        let last = asked.rsplit('\\').next().unwrap_or_default();
        target = path.with_file_name(last);
    } else {
        taking.check(disk, &target)?;
    }
    entries::rename(&path, &target).map_err(refused)?;
    disk.set_path(target);
    Ok(())
}

fn linked(disk: &Disk, from: User<u8>, taking: Taking) -> Result<(), NtStatus> {
    if disk.kind() == FileKind::Directory {
        return Err(NtStatus::FILE_IS_A_DIRECTORY);
    }
    let target = new_name(disk, from)?;
    taking.check(disk, &target)?;
    let made = entries::link(&disk.path(), &target);
    match made {
        Err(Errno::EXIST) if taking.replaces => {
            entries::remove_file(&target).map_err(refused)?;
            entries::link(&disk.path(), &target).map_err(refused)
        }
        made => made.map_err(refused),
    }
}

fn dispose(disk: &Disk, deletes: bool, at_once: bool, ignores_mark: bool) -> Result<(), NtStatus> {
    const CANNOT_DELETE: NtStatus = NtStatus(0xc000_0121);
    if deletes && !ignores_mark && disk.attributes()?.is_read_only() {
        return Err(CANNOT_DELETE);
    }
    if deletes && disk.kind() == FileKind::Directory && !disk.is_link() {
        let entries = Session::current().volume.layers().entries(&disk.path());
        if !entries.map_err(|_| NtStatus::ACCESS_DENIED)?.is_empty() {
            return Err(NtStatus::DIRECTORY_NOT_EMPTY);
        }
    }
    if deletes && at_once && disk.kind() != FileKind::Directory && !disk.is_stream() {
        return entries::remove_file(&disk.path()).map_err(refused);
    }
    disk.delete_on_close(deletes);
    Ok(())
}

fn set_basics(disk: &Disk, from: User<u8>) -> Result<(), NtStatus> {
    use rustix::fs::{Timespec, Timestamps, UTIME_OMIT};
    let [created, accessed, written, _] = from.cast::<[i64; 4]>().read()?;
    let time = |ticks: i64| {
        if ticks <= 0 {
            return Timespec {
                tv_sec: 0,
                tv_nsec: UTIME_OMIT,
            };
        }
        let ticks = ticks - UNIX_EPOCH_IN_TICKS;
        Timespec {
            tv_sec: ticks.div_euclid(10_000_000),
            tv_nsec: ticks.rem_euclid(10_000_000) * 100,
        }
    };
    let times = Timestamps {
        last_access: time(accessed),
        last_modification: time(written),
    };
    let path = disk.path();
    if disk.is_link() {
        return rustix::fs::utimensat(CWD, &path, &times, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(refused);
    }
    if accessed > 0 || written > 0 {
        rustix::fs::futimens(disk, &times).map_err(refused)?;
    }
    let flags = from.byte_offset(32).cast::<u32>().read()?;
    let flags = (flags != 0).then_some(flags & !flag::NORMAL);
    let created = (created > 0).then_some(created);
    if flags.is_some() || created.is_some() {
        mark(disk, &path, flags, created)?;
    }
    Ok(())
}

fn set_allocation(disk: &Disk, len: u64) -> Result<(), NtStatus> {
    let own = disk.attributes()?;
    if len < own.len {
        return rustix::fs::ftruncate(disk, len).map_err(refused);
    }
    if len > own.allocated
        && !disk.is_stream()
        && let Err(Errno::NOSPC) = rustix::fs::fallocate(disk, FallocateFlags::KEEP_SIZE, 0, len)
    {
        return Err(NtStatus::DISK_FULL);
    }
    Ok(())
}

fn change_disk(disk: &Disk, class: u32, from: User<u8>) -> Result<(), NtStatus> {
    const DELETES: u32 = 1;
    const AT_ONCE: u32 = 2;
    const IGNORES_MARK: u32 = 0x10;
    match class {
        BASIC => {
            set_basics(disk, from)?;
            disk.note_change(change::BASIC_INFO_CHANGE);
            Ok(())
        }
        END_OF_FILE => {
            rustix::fs::ftruncate(disk, from.cast::<u64>().read()?).map_err(refused)?;
            disk.note_change(change::DATA_TRUNCATION);
            Ok(())
        }
        DISPOSITION => dispose(disk, from.read()? != 0, false, false),
        DISPOSITION_EXTENDED => {
            let flags = from.cast::<u32>().read()?;
            dispose(
                disk,
                flags & DELETES != 0,
                flags & AT_ONCE != 0,
                flags & IGNORES_MARK != 0,
            )
        }
        RENAME => renamed(disk, from, Taking::simple(from)?),
        RENAME_EXTENDED => renamed(disk, from, Taking::extended(from)?),
        LINK => linked(disk, from, Taking::simple(from)?),
        LINK_EXTENDED => linked(disk, from, Taking::extended(from)?),
        ALLOCATION => set_allocation(disk, from.cast::<u64>().read()?),
        VALID_LEN | STORAGE_RESERVE | TRACKING | SHORT_NAME | CASE_SENSITIVITY => Ok(()),
        class => {
            tracing::warn!(class, "unknown file setting");
            Err(NtStatus::INVALID_INFO_CLASS)
        }
    }
}

fn given_bytes(from: User<u8>, len: u32) -> Result<Vec<u8>, NtStatus> {
    let mut bytes = vec![0; len as usize];
    copy_in(from.address(), &mut bytes)?;
    Ok(bytes)
}

pub(in crate::services) fn set_information(
    handle: Handle,
    block: User<IoStatusBlock>,
    from: User<u8>,
    len: u32,
    class: u32,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    match class {
        POSITION => {
            let position = from.cast::<u64>().read()?;
            file.position.store(position, Ordering::Release);
        }
        COMPLETION | REPLACE_COMPLETION => {
            let [port, key] = from.cast::<[u64; 2]>().read()?;
            file.completion.report_to(file_object(Handle(port))?, key)?;
        }
        COMPLETION_NOTIFICATION => file.completion.set_modes(from.cast::<u32>().read()?),
        IO_PRIORITY => {}
        class => match file.device() {
            Some(device) => device.set(class, &given_bytes(from, len)?)?,
            None if class == pipe::class::MODES => {
                let disk = file.disk()?;
                if !disk.is_pipe() {
                    return Err(NtStatus::INVALID_PARAMETER);
                }
                disk.set_pipe_modes(&given_bytes(from, len)?)?;
            }
            None => {
                if file.known_to_filters.load(Ordering::Acquire) != 0 {
                    let data = &given_bytes(from, len)?;
                    drivers::file_used(file, FileDeed::Change { class, data })?;
                }
                change_disk(file.disk()?, class, from)?;
            }
        },
    }
    finish(block, NtStatus::SUCCESS, 0)
}

fn attributes_at(name: User<ObjectAttributes>) -> Result<(PathBuf, Attributes), NtStatus> {
    let name = Name::read(name)?;
    match locate(&name)? {
        Location::Disk { path, .. } => match Attributes::of_path(&path) {
            Ok(attributes) => Ok((path, attributes)),
            Err(NtStatus::OBJECT_NAME_NOT_FOUND) => {
                tracing::trace!(path = name.path, "no such file");
                Err(missing(&path))
            }
            Err(status) => Err(status),
        },
        _ => {
            tracing::trace!(path = name.path, "no such file");
            Err(NtStatus::OBJECT_NAME_NOT_FOUND)
        }
    }
}

pub(in crate::services) fn query_attributes(name: User<ObjectAttributes>, to: User<u8>) -> Reply {
    basic(&attributes_at(name)?.1).reply(to, u32::MAX, User::new(0))
}

pub(in crate::services) fn query_full_attributes(
    name: User<ObjectAttributes>,
    to: User<u8>,
) -> Reply {
    network_open(&attributes_at(name)?.1).reply(to, u32::MAX, User::new(0))
}
