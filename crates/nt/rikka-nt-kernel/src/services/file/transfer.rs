use rikka_nt_abi::memory::PAGE_SIZE;
use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus};
use rikka_nt_journal::reason as change;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::atomic::Ordering;

use super::super::arguments::Reply;
use crate::cpu::{User, blocked, copy_in, copy_out};
use crate::drivers::{self, FileDeed};
use crate::files::{Disk, File, FileKind, refused, right};
use crate::io::{BlockForm, Progress, Target};

use super::{AT_END, AT_POSITION, file_object, finish, perform, signal};

fn transfer_offset(file: &File, disk: &Disk, offset: User<i64>) -> Result<u64, NtStatus> {
    let given = match offset.given() {
        Some(offset) => offset.read()?,
        None => AT_POSITION,
    };
    match given {
        AT_POSITION => Ok(file.position.load(Ordering::Acquire)),
        AT_END => Ok(disk.attributes()?.len),
        offset => u64::try_from(offset).map_err(|_| NtStatus::INVALID_PARAMETER),
    }
}

fn transferred(count: isize) -> Result<usize, NtStatus> {
    usize::try_from(count).map_err(|_| {
        refused(
            rustix::io::Errno::from_io_error(&std::io::Error::last_os_error())
                .unwrap_or(rustix::io::Errno::IO),
        )
    })
}

fn uninterrupted(mut call: impl FnMut() -> isize) -> Result<usize, NtStatus> {
    loop {
        let count = blocked(&mut call);
        let is_interrupted =
            count < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
        if !is_interrupted {
            return transferred(count);
        }
    }
}

fn perform_on_disk(
    file: &File,
    target: Target,
    operation: impl FnOnce() -> Result<Progress, NtStatus>,
) -> Reply {
    if target.is_heard_by_others() || file.completion.has_port() {
        return perform(file, target, |_| operation());
    }
    let progress = operation()?;
    target.report_alone(&progress, file.is_synchronous())
}

fn read_disk(
    file: &File,
    disk: &Disk,
    target: &Target,
    offset: User<i64>,
) -> Result<Progress, NtStatus> {
    let number = disk.as_fd().as_raw_fd();
    let (to, len) = (target.to as *mut _, target.len);
    let count = if disk.is_seekable() {
        let at = transfer_offset(file, disk, offset)?;
        if disk
            .opened()
            .is_some_and(|opened| opened.is_locked_out(at, len as u64, false))
        {
            return Err(NtStatus::FILE_LOCK_CONFLICT);
        }
        let count = transferred(unsafe { libc::pread(number, to, len, at as i64) })?;
        file.position.store(at + count as u64, Ordering::Release);
        let (to, len) = (target.to, count as u64);
        drivers::file_used(
            file,
            FileDeed::Read {
                to,
                len,
                offset: at,
            },
        )?;
        count
    } else {
        disk.expect_bytes()?;
        uninterrupted(|| unsafe { libc::read(number, to, len) })?
    };
    if count == 0 && len > 0 {
        return Err(if disk.kind() == FileKind::Pipe {
            NtStatus::PIPE_BROKEN
        } else {
            NtStatus::END_OF_FILE
        });
    }
    Ok(Progress::Moved(count))
}

fn write_disk(
    file: &File,
    disk: &Disk,
    target: &Target,
    offset: User<i64>,
) -> Result<Progress, NtStatus> {
    let number = disk.as_fd().as_raw_fd();
    let len = target.len;
    let start = if disk.is_seekable() {
        let appends = file.access & (right::WRITE_DATA | right::APPEND_DATA) == right::APPEND_DATA;
        let start = if appends {
            disk.attributes()?.len
        } else {
            transfer_offset(file, disk, offset)?
        };
        if disk
            .opened()
            .is_some_and(|opened| opened.is_locked_out(start, len as u64, true))
        {
            return Err(NtStatus::FILE_LOCK_CONFLICT);
        }
        let (from, len, offset) = (target.to, len as u64, start);
        drivers::file_used(file, FileDeed::Write { from, len, offset })?;
        Some(start)
    } else {
        None
    };
    let mut done = 0;
    while done < len {
        let (at, left) = ((target.to + done as u64) as *const _, len - done);
        done += match start {
            Some(start) => {
                let place = (start + done as u64) as i64;
                transferred(unsafe { libc::pwrite(number, at, left, place) })?
            }
            None => uninterrupted(|| unsafe { libc::write(number, at, left) })?,
        };
    }
    if let Some(start) = start {
        file.position.store(start + done as u64, Ordering::Release);
        disk.note_change(change::DATA_OVERWRITE);
    }
    Ok(Progress::Moved(done))
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn read_file(
    handle: Handle,
    event: Handle,
    routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    to: u64,
    len: u32,
    offset: User<i64>,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    let target = Target {
        event,
        routine,
        context,
        block,
        form: BlockForm::Wrapped,
        to,
        len: len as usize,
    };
    match file.device() {
        Some(device) => perform(file, target, |request| device.read(request)),
        None => {
            let disk = file.disk()?;
            perform_on_disk(file, target, || read_disk(file, disk, &target, offset))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn write_file(
    handle: Handle,
    event: Handle,
    routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    from: u64,
    len: u32,
    offset: User<i64>,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    let target = Target {
        event,
        routine,
        context,
        block,
        form: BlockForm::Wrapped,
        to: from,
        len: len as usize,
    };
    match file.device() {
        Some(device) => {
            let mut bytes = vec![0; len as usize];
            copy_in(from, &mut bytes)?;
            perform(file, target, |request| device.write(bytes, request))
        }
        None => {
            let disk = file.disk()?;
            perform_on_disk(file, target, || write_disk(file, disk, &target, offset))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn copy_chunk(
    from: Handle,
    to: Handle,
    event: Handle,
    block: User<IoStatusBlock>,
    len: u32,
    from_offset: User<u64>,
    to_offset: User<u64>,
    _from_key: u64,
    _to_key: u64,
    _flags: u32,
) -> Reply {
    let (from, to) = (file_object(from)?, file_object(to)?);
    let from = from.expect::<File>()?.disk()?;
    let to = to.expect::<File>()?.disk()?;
    let (mut from_at, mut to_at) = (from_offset.read()?, to_offset.read()?);
    let mut left = len as usize;
    while left > 0 {
        let copied =
            rustix::fs::copy_file_range(from, Some(&mut from_at), to, Some(&mut to_at), left);
        let count = match copied {
            Ok(count) => count,
            Err(
                rustix::io::Errno::XDEV | rustix::io::Errno::INVAL | rustix::io::Errno::OPNOTSUPP,
            ) => {
                let mut bytes = vec![0; left.min(0x10_0000)];
                let read = rustix::io::pread(from, &mut bytes, from_at).map_err(refused)?;
                let written = rustix::io::pwrite(to, &bytes[..read], to_at).map_err(refused)?;
                from_at += written as u64;
                to_at += written as u64;
                written
            }
            Err(error) => return Err(refused(error)),
        };
        if count == 0 {
            break;
        }
        left -= count;
    }
    signal(event)?;
    let done = len as usize - left;
    if done == 0 && len > 0 {
        return finish(block, NtStatus::END_OF_FILE, 0);
    }
    finish(block, NtStatus::SUCCESS, done as u64)
}

fn segments(list: User<u64>, len: u32) -> Result<Vec<u64>, NtStatus> {
    list.read_all((len as usize).div_ceil(PAGE_SIZE))
}

#[allow(clippy::too_many_arguments)]
fn transfer_pages(
    handle: Handle,
    event: Handle,
    block: User<IoStatusBlock>,
    pages: User<u64>,
    len: u32,
    offset: User<i64>,
    context: u64,
    move_page: impl Fn(&Disk, u64, usize, u64) -> Result<usize, NtStatus>,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    let disk = file.disk()?;
    let start = transfer_offset(file, disk, offset)?;
    let pages = segments(pages, len)?;
    let target = Target {
        event,
        routine: 0,
        context,
        block,
        form: BlockForm::Wrapped,
        to: 0,
        len: len as usize,
    };
    perform(file, target, |_| {
        let mut done = 0;
        for page in pages {
            let part = (len as usize - done).min(PAGE_SIZE);
            let moved = move_page(disk, page, part, start + done as u64)?;
            done += moved;
            if moved < part {
                break;
            }
        }
        if done == 0 && len > 0 {
            return Err(NtStatus::END_OF_FILE);
        }
        Ok(Progress::Moved(done))
    })
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn read_pages(
    handle: Handle,
    event: Handle,
    _routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    pages: User<u64>,
    len: u32,
    offset: User<i64>,
) -> Reply {
    transfer_pages(
        handle,
        event,
        block,
        pages,
        len,
        offset,
        context,
        |disk, page, len, at| {
            let mut bytes = vec![0; len];
            let read = rustix::io::pread(disk, &mut bytes, at).map_err(refused)?;
            copy_out(page, &bytes[..read])?;
            Ok(read)
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn write_pages(
    handle: Handle,
    event: Handle,
    _routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    pages: User<u64>,
    len: u32,
    offset: User<i64>,
) -> Reply {
    transfer_pages(
        handle,
        event,
        block,
        pages,
        len,
        offset,
        context,
        |disk, page, len, at| {
            let mut bytes = vec![0; len];
            copy_in(page, &mut bytes)?;
            rustix::io::pwrite(disk, &bytes, at).map_err(refused)
        },
    )
}
