use std::os::fd::{AsFd, AsRawFd as _};

use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus};
use rustix::fs::{FallocateFlags, SeekFrom};
use rustix::io::Errno;

use super::super::arguments::Reply;
use super::super::fields::Fields;
use super::{BLOCK_LEN, SECTOR_LEN, file_object, finish, perform};
use crate::cpu::{User, copy_in};
use crate::devices::{Control, pipe};
use crate::files::{CacheWish, Disk, File, FileKind, journal, mark_sparse, refused, reparse};
use crate::io::{BlockForm, Progress, Target};
use crate::session::Session;

mod code {
    pub(super) const REQUEST_LEVEL_1: u32 = 0x9_0000;
    pub(super) const REQUEST_LEVEL_2: u32 = 0x9_0004;
    pub(super) const REQUEST_BATCH: u32 = 0x9_0008;
    pub(super) const REQUEST_FILTER: u32 = 0x9_005c;
    pub(super) const REQUEST_CACHING: u32 = 0x9_0240;
    pub(super) const IS_MOUNTED: u32 = 0x9_0028;
    pub(super) const GET_COMPRESSION: u32 = 0x9_003c;
    pub(super) const SET_COMPRESSION: u32 = 0x9_c040;
    pub(super) const GET_VOLUME_DATA: u32 = 0x9_0064;
    pub(super) const DELETE_OBJECT_ID: u32 = 0x9_00a0;
    pub(super) const SET_REPARSE_POINT: u32 = 0x9_00a4;
    pub(super) const GET_REPARSE_POINT: u32 = 0x9_00a8;
    pub(super) const DELETE_REPARSE_POINT: u32 = 0x9_00ac;
    pub(super) const SET_SPARSE: u32 = 0x9_00c4;
    pub(super) const SET_ZERO_DATA: u32 = 0x9_80c8;
    pub(super) const QUERY_ALLOCATED_RANGES: u32 = 0x9_40cf;
    pub(super) const READ_CHANGE_NUMBER: u32 = 0x9_00eb;
    pub(super) const CLOSE_CHANGE_RECORD: u32 = 0x9_00ef;
    pub(super) const DUPLICATE_EXTENTS: u32 = 0x9_8344;
}

const FILE_SYSTEM: u32 = 9;

fn words<const COUNT: usize>(input: &[u8]) -> Result<[u64; COUNT], NtStatus> {
    let (words, _) = input.as_chunks::<8>();
    let words = words
        .get(..COUNT)
        .ok_or(NtStatus::INVALID_PARAMETER)?
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect::<Vec<_>>();
    words.try_into().map_err(|_| NtStatus::INVALID_PARAMETER)
}

fn clear(disk: &Disk, start: u64, end: u64) -> Result<(), NtStatus> {
    let end = end.min(disk.attributes()?.len);
    if start >= end {
        return Ok(());
    }
    let hole = FallocateFlags::PUNCH_HOLE | FallocateFlags::KEEP_SIZE;
    match rustix::fs::fallocate(disk, hole, start, end - start) {
        Err(Errno::OPNOTSUPP) => {
            let zeros = vec![0; BLOCK_LEN as usize];
            let mut at = start;
            while at < end {
                let len = (end - at).min(BLOCK_LEN) as usize;
                at += rustix::io::pwrite(disk, &zeros[..len], at).map_err(refused)? as u64;
            }
            Ok(())
        }
        done => done.map_err(refused),
    }
}

fn allocated(file: impl AsFd, start: u64, end: u64) -> Vec<(u64, u64)> {
    let mut ranges = Vec::new();
    let mut at = start;
    while at < end
        && let Ok(from) = rustix::fs::seek(&file, SeekFrom::Data(at))
        && from < end
    {
        let to = rustix::fs::seek(&file, SeekFrom::Hole(from)).unwrap_or(end);
        ranges.push((from, to.min(end) - from));
        at = to;
    }
    ranges
}

fn duplicate(disk: &Disk, input: &[u8]) -> Result<(), NtStatus> {
    let [source, from, to, len] = words(input)?;
    let source = file_object(Handle(source))?;
    let source = source.expect::<File>()?.disk()?;
    let range = libc::file_clone_range {
        src_fd: source.as_fd().as_raw_fd().into(),
        src_offset: from,
        src_length: len,
        dest_offset: to,
    };
    let done = unsafe {
        libc::ioctl(
            disk.as_fd().as_raw_fd(),
            libc::FICLONERANGE as _,
            &raw const range,
        )
    };
    if done == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    Err(Errno::from_io_error(&error).map_or(NtStatus::UNSUCCESSFUL, refused))
}

fn volume_data(disk: &Disk) -> Result<Fields, NtStatus> {
    const RECORD_LEN: u32 = 1024;
    let sizes = rustix::fs::fstatvfs(disk).map_err(refused)?;
    let clusters = |count: u64| count * sizes.f_frsize / BLOCK_LEN;
    let serial = Session::current().volume_of(&disk.path()).serial();
    let fields = Fields::default()
        .word(serial.into())
        .word(sizes.f_blocks * sizes.f_frsize / u64::from(SECTOR_LEN))
        .word(clusters(sizes.f_blocks))
        .word(clusters(sizes.f_bfree))
        .word(0)
        .half(SECTOR_LEN)
        .half(BLOCK_LEN as u32)
        .half(RECORD_LEN)
        .half(0);
    Ok((0..5).fold(fields, |fields, _| fields.word(0)))
}

fn answer(disk: &Disk, code: u32, input: &[u8], capacity: usize) -> Result<Vec<u8>, NtStatus> {
    let path = disk.path();
    let is_directory = disk.kind() == FileKind::Directory;
    let nothing = Ok(Vec::new());
    match code {
        code::GET_REPARSE_POINT => reparse::describe(disk, &path),
        code::SET_REPARSE_POINT => {
            if reparse::attach(disk, &path, is_directory, input)? {
                disk.became_link();
            }
            nothing
        }
        code::DELETE_REPARSE_POINT => {
            reparse::detach(disk, &path, input)?;
            nothing
        }
        code::SET_SPARSE => {
            mark_sparse(disk, &path, input.first().is_none_or(|is_set| *is_set != 0))?;
            nothing
        }
        code::SET_ZERO_DATA => {
            let [start, end] = words(input)?;
            clear(disk, start, end)?;
            nothing
        }
        code::QUERY_ALLOCATED_RANGES => {
            const RANGE_LEN: usize = 16;
            let [start, len] = words(input)?;
            let end = start.saturating_add(len).min(disk.attributes()?.len);
            let ranges = allocated(disk, start, end);
            let bytes = ranges
                .iter()
                .flat_map(|(start, len)| [start.to_le_bytes(), len.to_le_bytes()])
                .flatten()
                .collect::<Vec<u8>>();
            if capacity < RANGE_LEN && !bytes.is_empty() {
                return Err(NtStatus::BUFFER_TOO_SMALL);
            }
            Ok(bytes)
        }
        code::DUPLICATE_EXTENTS => {
            duplicate(disk, input)?;
            nothing
        }
        code::GET_VOLUME_DATA => Ok(volume_data(disk)?.into_bytes()),
        code::GET_COMPRESSION => Ok(vec![0; 2]),
        code::IS_MOUNTED
        | code::SET_COMPRESSION
        | code::DELETE_OBJECT_ID
        | code::CLOSE_CHANGE_RECORD => nothing,
        code::REQUEST_LEVEL_1
        | code::REQUEST_LEVEL_2
        | code::REQUEST_BATCH
        | code::REQUEST_FILTER => Err(NtStatus::OPLOCK_NOT_GRANTED),
        code::READ_CHANGE_NUMBER => Session::current().change_journal.tell(&path),
        journal::code::QUERY => Session::current().change_journal.describe(capacity),
        code if code >> 16 != FILE_SYSTEM => Err(NtStatus::INVALID_PARAMETER),
        code => {
            tracing::debug!(code = format_args!("{code:#x}"), "unknown control code");
            Err(NtStatus::INVALID_DEVICE_REQUEST)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn control(
    handle: Handle,
    event: Handle,
    routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    code: u32,
    from: u64,
    from_len: u32,
    to: u64,
    to_len: u32,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    let mut input = vec![0; from_len as usize];
    if copy_in(from, &mut input).is_err() {
        input.clear();
    }
    let capacity = to_len as usize;
    let target = Target {
        event,
        routine,
        context,
        block,
        form: BlockForm::Wrapped,
        to,
        len: capacity,
    };
    if let Some(device) = file.device() {
        let call = Control {
            code,
            input,
            raw_input: from,
            input_len: from_len as usize,
            capacity,
        };
        return perform(file, target, |request| device.control(call, request));
    }
    let disk = file.disk()?;
    if code == pipe::code::PEEK && disk.is_pipe() {
        return perform(file, target, |_| disk.peek(capacity));
    }
    if code == code::REQUEST_CACHING {
        let wish = CacheWish::read(&input)?;
        let opened = disk.opened().ok_or(NtStatus::OPLOCK_NOT_GRANTED)?;
        return perform(file, target, |request| {
            opened.remember(wish, request)?;
            Ok(Progress::Pending)
        });
    }
    let bytes = answer(disk, code, &input, capacity)?;
    let len = bytes.len().min(capacity);
    User::<u8>::new(to).write_all(&bytes[..len])?;
    super::signal(event)?;
    let status = if len < bytes.len() {
        NtStatus::BUFFER_OVERFLOW
    } else {
        NtStatus::SUCCESS
    };
    finish(block, status, len as u64)
}
