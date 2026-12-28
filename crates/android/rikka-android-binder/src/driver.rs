use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;

pub(crate) const PROTOCOL: i32 = 8;

const fn request(direction: u64, number: u64, len: usize) -> u64 {
    direction << 30 | (len as u64) << 16 | (b'b' as u64) << 8 | number
}
const WRITE: u64 = 1;
const READ: u64 = 2;

const WRITE_READ: u64 = request(READ | WRITE, 1, size_of::<Exchange>());
const SET_MAX_THREADS: u64 = request(WRITE, 5, 4);
const THREAD_EXIT: u64 = request(WRITE, 8, 4);
const VERSION: u64 = request(READ | WRITE, 9, 4);
const SET_CONTEXT_MANAGER: u64 = request(WRITE, 13, size_of::<FlatObject>());

const fn command(direction: u64, letter: u8, number: u32, len: usize) -> u32 {
    (direction << 30 | (len as u64) << 16 | (letter as u64) << 8) as u32 | number
}

pub(crate) const BC_TRANSACTION: u32 = command(WRITE, b'c', 0, size_of::<Transaction>());
pub(crate) const BC_REPLY: u32 = command(WRITE, b'c', 1, size_of::<Transaction>());
pub(crate) const BC_FREE_BUFFER: u32 = command(WRITE, b'c', 3, 8);
pub(crate) const BC_ACQUIRE: u32 = command(WRITE, b'c', 5, 4);
pub(crate) const BC_RELEASE: u32 = command(WRITE, b'c', 6, 4);
pub(crate) const BC_INCREFS_DONE: u32 = command(WRITE, b'c', 8, 16);
pub(crate) const BC_ACQUIRE_DONE: u32 = command(WRITE, b'c', 9, 16);
pub(crate) const BC_REGISTER_LOOPER: u32 = command(0, b'c', 11, 0);
pub(crate) const BC_ENTER_LOOPER: u32 = command(0, b'c', 12, 0);
pub(crate) const BC_REQUEST_DEATH: u32 = command(WRITE, b'c', 14, 12);
pub(crate) const BC_CLEAR_DEATH: u32 = command(WRITE, b'c', 15, 12);
pub(crate) const BC_DEAD_DONE: u32 = command(WRITE, b'c', 16, 8);

pub(crate) const BR_ERROR: u32 = command(READ, b'r', 0, 4);
pub(crate) const BR_OK: u32 = command(0, b'r', 1, 0);
pub(crate) const BR_TRANSACTION_CONTEXT: u32 =
    command(READ, b'r', 2, size_of::<ContextTransaction>());
pub(crate) const BR_TRANSACTION: u32 = command(READ, b'r', 2, size_of::<Transaction>());
pub(crate) const BR_REPLY: u32 = command(READ, b'r', 3, size_of::<Transaction>());
pub(crate) const BR_DEAD_REPLY: u32 = command(0, b'r', 5, 0);
pub(crate) const BR_TRANSACTION_COMPLETE: u32 = command(0, b'r', 6, 0);
pub(crate) const BR_INCREFS: u32 = command(READ, b'r', 7, 16);
pub(crate) const BR_ACQUIRE: u32 = command(READ, b'r', 8, 16);
pub(crate) const BR_RELEASE: u32 = command(READ, b'r', 9, 16);
pub(crate) const BR_DECREFS: u32 = command(READ, b'r', 10, 16);
pub(crate) const BR_NOOP: u32 = command(0, b'r', 12, 0);
pub(crate) const BR_SPAWN_LOOPER: u32 = command(0, b'r', 13, 0);
pub(crate) const BR_DEAD_BINDER: u32 = command(READ, b'r', 15, 8);
pub(crate) const BR_CLEAR_DEATH_DONE: u32 = command(READ, b'r', 16, 8);
pub(crate) const BR_FAILED_REPLY: u32 = command(0, b'r', 17, 0);
pub(crate) const BR_FROZEN_REPLY: u32 = command(0, b'r', 18, 0);
pub(crate) const BR_ONEWAY_SPAM_SUSPECT: u32 = command(0, b'r', 19, 0);
pub(crate) const BR_TRANSACTION_PENDING_FROZEN: u32 = command(0, b'r', 20, 0);

pub(crate) const TF_ONE_WAY: u32 = 0x01;
pub(crate) const TF_STATUS_CODE: u32 = 0x08;
pub(crate) const TF_ACCEPT_FDS: u32 = 0x10;

const fn object_type(letters: &[u8; 3]) -> u32 {
    u32::from_be_bytes([letters[0], letters[1], letters[2], 0x85])
}
pub(crate) const TYPE_BINDER: u32 = object_type(b"sb*");
pub(crate) const TYPE_HANDLE: u32 = object_type(b"sh*");
pub(crate) const TYPE_FD: u32 = object_type(b"fd*");

pub(crate) const FLAG_ACCEPTS_FDS: u32 = 0x100;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct FlatObject {
    pub(crate) kind: u32,
    pub(crate) flags: u32,
    /// A pointer of the sender, a handle or a file descriptor.
    pub(crate) value: u64,
    pub(crate) cookie: u64,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct Transaction {
    pub(crate) target: u64,
    pub(crate) cookie: u64,
    pub(crate) code: u32,
    pub(crate) flags: u32,
    pub(crate) sender_process: i32,
    pub(crate) sender_user: u32,
    pub(crate) data_len: u64,
    pub(crate) offsets_len: u64,
    pub(crate) data: u64,
    pub(crate) offsets: u64,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct ContextTransaction {
    pub(crate) transaction: Transaction,
    pub(crate) context: u64,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Exchange {
    write_len: u64,
    written: u64,
    write: u64,
    read_len: u64,
    read: u64,
    read_buffer: u64,
}

const _: () = {
    assert!(size_of::<FlatObject>() == 24);
    assert!(size_of::<Transaction>() == 64);
    assert!(size_of::<Exchange>() == 48);
};

/// Hands commands to the driver and takes at most `answers.len()` bytes of
/// answers, waiting for some unless `answers` is empty. Returns how many came.
pub(crate) fn exchange(
    device: &File,
    commands: &mut Vec<u8>,
    answers: &mut [u8],
) -> io::Result<usize> {
    loop {
        let mut exchange = Exchange {
            write_len: commands.len() as u64,
            write: commands.as_ptr() as u64,
            read_len: answers.len() as u64,
            read_buffer: answers.as_mut_ptr() as u64,
            ..Exchange::default()
        };
        let result = control(device, WRITE_READ, &mut exchange);
        commands.drain(..exchange.written as usize);
        match result {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
            Ok(()) if commands.is_empty() => return Ok(exchange.read as usize),
            Ok(()) => {}
        }
    }
}

pub(crate) fn version(device: &File) -> io::Result<i32> {
    let mut version = 0;
    control(device, VERSION, &mut version)?;
    Ok(version)
}

pub(crate) fn set_max_threads(device: &File, mut count: u32) -> io::Result<()> {
    control(device, SET_MAX_THREADS, &mut count)
}

pub(crate) fn set_context_manager(device: &File) -> io::Result<()> {
    let mut object = FlatObject {
        flags: FLAG_ACCEPTS_FDS,
        ..FlatObject::default()
    };
    control(device, SET_CONTEXT_MANAGER, &mut object)
}

pub(crate) fn exit_thread(device: &File) {
    let _ = control(device, THREAD_EXIT, &mut 0_i32);
}

fn control<T>(device: &File, request: u64, value: &mut T) -> io::Result<()> {
    match unsafe { libc::ioctl(device.as_raw_fd(), request, value) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}
