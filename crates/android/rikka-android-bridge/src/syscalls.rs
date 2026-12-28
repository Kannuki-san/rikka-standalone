use std::ffi::c_char;
use std::sync::mpsc::channel;

use rikka_android_cpu::{Closure, call_guest, closure_pointer, guest_symbol};

use crate::files::{Found, find, make_file};
use crate::numbers::{NONE, NUMBERS};
use crate::thread::{Activity, Child, Halted, Thread, number, run_child};
use crate::{memory, signals};

const NOT_THERE: u64 = -(libc::ENOSYS as i64) as u64;
const INVALID: u64 = -(libc::EINVAL as i64) as u64;
const NO_ROOM: u64 = -(libc::ENOMEM as i64) as u64;
const AGAIN: u64 = -(libc::EAGAIN as i64) as u64;

/// The calls of ARM64 that need more than another number.
mod calls {
    pub(super) const EPOLL_CTL: u64 = 21;
    pub(super) const EPOLL_PWAIT: u64 = 22;
    pub(super) const FCNTL: u64 = 25;
    pub(super) const FACCESSAT: u64 = 48;
    pub(super) const OPENAT: u64 = 56;
    pub(super) const PIPE: u64 = 59;
    pub(super) const READLINKAT: u64 = 78;
    pub(super) const FSTATAT: u64 = 79;
    pub(super) const FSTAT: u64 = 80;
    pub(super) const EXIT: u64 = 93;
    pub(super) const SET_TID_ADDRESS: u64 = 96;
    pub(super) const SIGALTSTACK: u64 = 132;
    pub(super) const RT_SIGACTION: u64 = 134;
    pub(super) const UNAME: u64 = 160;
    pub(super) const PRCTL: u64 = 167;
    pub(super) const MUNMAP: u64 = 215;
    pub(super) const CLONE: u64 = 220;
    pub(super) const MMAP: u64 = 222;
    pub(super) const MPROTECT: u64 = 226;
    pub(super) const STATX: u64 = 291;
    pub(super) const RSEQ: u64 = 293;
    pub(super) const CLONE3: u64 = 435;
    pub(super) const OPENAT2: u64 = 437;
    pub(super) const FACCESSAT2: u64 = 439;
    pub(super) const EPOLL_PWAIT2: u64 = 441;
}

/// Does what a program asks the kernel for. The thread may end by that.
pub(crate) fn answer(thread: &mut Thread) -> Option<Halted> {
    let cpu = thread.cpu();
    let number = cpu.x[8];
    let arguments: [u64; 6] = std::array::from_fn(|index| cpu.x[index]);
    let [first, second, third, fourth, fifth, _] = arguments;
    let result = unsafe {
        match number {
            calls::EXIT => return Some(Halted::Ended),
            calls::MMAP => memory::map(arguments),
            calls::MPROTECT => memory::protect(arguments),
            calls::MUNMAP => memory::unmap(arguments),
            calls::RT_SIGACTION => signals::set_action(first, second, third),
            calls::SIGALTSTACK => signals::set_alternate_stack(thread, first, second),
            calls::SET_TID_ADDRESS => {
                thread.number_place = first;
                crate::thread::number() as u64
            }
            calls::CLONE => clone(thread, arguments),
            calls::CLONE3 | calls::RSEQ => NOT_THERE,
            calls::PRCTL => control_process(arguments),
            calls::UNAME => name_system(arguments),
            calls::OPENAT => open(thread, arguments),
            calls::OPENAT2 | calls::FACCESSAT | calls::FACCESSAT2 | calls::READLINKAT
            | calls::STATX => with_path(thread, number, arguments),
            calls::FSTATAT => {
                let mut stat = std::mem::zeroed();
                let at = [first, second, &raw mut stat as u64, fourth, 0, 0];
                let result = with_path(thread, number, at);
                write_stat(result, &stat, third)
            }
            calls::FSTAT => {
                let mut stat = std::mem::zeroed();
                let at = [first, &raw mut stat as u64, 0, 0, 0, 0];
                write_stat(memory::call(libc::SYS_fstat, at), &stat, second)
            }
            calls::FCNTL => control_file(thread, arguments),
            calls::PIPE => {
                let flags = open_flags(second);
                memory::call(libc::SYS_pipe2, [first, flags, 0, 0, 0, 0])
            }
            calls::EPOLL_CTL => control_events(arguments),
            calls::EPOLL_PWAIT | calls::EPOLL_PWAIT2 => {
                wait_for_events(thread, number, arguments)
            }
            number => {
                let _ = fifth;
                pass(thread, number, arguments)
            }
        }
    };
    thread.cpu().x[0] = result;
    None
}

/// Hands a call to the kernel as it is.
fn pass(thread: &mut Thread, number: u64, arguments: [u64; 6]) -> u64 {
    match NUMBERS.get(number as usize) {
        None | Some(&NONE) => NOT_THERE,
        Some(number) => thread.during(Activity::Waiting, |_| unsafe {
            memory::call((*number).into(), arguments)
        }),
    }
}

/// Flags of open files that ARM64 has other bits for.
const FLAGS: [(u64, u64); 4] = [
    (0o040_000, libc::O_DIRECTORY as u64),
    (0o100_000, libc::O_NOFOLLOW as u64),
    (0o200_000, libc::O_DIRECT as u64),
    (0o400_000, 0o100_000),
];

fn open_flags(flags: u64) -> u64 {
    exchange(flags, FLAGS)
}

fn exchange(flags: u64, pairs: [(u64, u64); 4]) -> u64 {
    let others = pairs.iter().fold(flags, |flags, (from, _)| flags & !from);
    let changed = pairs.iter().filter(|(from, _)| flags & from != 0);
    changed.fold(others, |all, (_, to)| all | to)
}

unsafe fn open(thread: &mut Thread, mut arguments: [u64; 6]) -> u64 {
    arguments[2] = open_flags(arguments[2]);
    match unsafe { find(arguments[1] as *const c_char) } {
        Found::Same => pass(thread, calls::OPENAT, arguments),
        Found::Other(path) => {
            arguments[1] = path.as_ptr() as u64;
            pass(thread, calls::OPENAT, arguments)
        }
        Found::Content(content) => {
            make_file(&content).map_or(NO_ROOM, |file| file as u64)
        }
    }
}

/// Does what has the path of a file as its second argument.
unsafe fn with_path(thread: &mut Thread, number: u64, mut arguments: [u64; 6]) -> u64 {
    let path = unsafe { find(arguments[1] as *const c_char) };
    if let Found::Other(path) = &path {
        if number == calls::READLINKAT {
            let text = path.as_bytes();
            let len = text.len().min(arguments[3] as usize);
            unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), arguments[2] as *mut u8, len) };
            return len as u64;
        }
        arguments[1] = path.as_ptr() as u64;
    }
    pass(thread, number, arguments)
}

/// What ARM64 is told about a file.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Stat {
    device: u64,
    number: u64,
    mode: u32,
    links: u32,
    user: u32,
    group: u32,
    stands_for: u64,
    unused: u64,
    len: i64,
    block_len: i32,
    unused_too: i32,
    blocks: i64,
    times: [i64; 6],
    rest: [u32; 2],
}

unsafe fn write_stat(result: u64, stat: &libc::stat, to: u64) -> u64 {
    if result == 0 {
        let stat = Stat {
            device: stat.st_dev,
            number: stat.st_ino,
            mode: stat.st_mode,
            links: stat.st_nlink as u32,
            user: stat.st_uid,
            group: stat.st_gid,
            stands_for: stat.st_rdev,
            len: stat.st_size,
            block_len: stat.st_blksize as i32,
            blocks: stat.st_blocks,
            times: [
                stat.st_atime,
                stat.st_atime_nsec,
                stat.st_mtime,
                stat.st_mtime_nsec,
                stat.st_ctime,
                stat.st_ctime_nsec,
            ],
            ..Stat::default()
        };
        unsafe { (to as *mut Stat).write(stat) };
    }
    result
}

fn control_file(thread: &mut Thread, mut arguments: [u64; 6]) -> u64 {
    const GET_FLAGS: u64 = libc::F_GETFL as u64;
    const SET_FLAGS: u64 = libc::F_SETFL as u64;
    if arguments[1] == SET_FLAGS {
        arguments[2] = open_flags(arguments[2]);
    }
    let result = pass(thread, calls::FCNTL, arguments);
    if arguments[1] == GET_FLAGS && !memory::has_failed(result) {
        return exchange(result, FLAGS.map(|(foreign, own)| (own, foreign)));
    }
    result
}

/// An event the way ARM64 lays it out. This machine leaves no gap in it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Event {
    events: u32,
    data: u64,
}

unsafe fn control_events(mut arguments: [u64; 6]) -> u64 {
    let mut event;
    if arguments[3] != 0 {
        let wanted = unsafe { (arguments[3] as *const Event).read() };
        event = libc::epoll_event {
            events: wanted.events,
            u64: wanted.data,
        };
        arguments[3] = &raw mut event as u64;
    }
    unsafe { memory::call(libc::SYS_epoll_ctl, arguments) }
}

fn wait_for_events(thread: &mut Thread, number: u64, mut arguments: [u64; 6]) -> u64 {
    const MOST: u64 = 4096;
    let to = arguments[1] as *mut Event;
    let count = arguments[2].min(MOST);
    let none = libc::epoll_event { events: 0, u64: 0 };
    let mut events = vec![none; count as usize];
    arguments[1] = events.as_mut_ptr() as u64;
    arguments[2] = count;
    let result = pass(thread, number, arguments);
    if !memory::has_failed(result) {
        for (index, event) in events[..result as usize].iter().enumerate() {
            let event = Event {
                events: event.events,
                data: event.u64,
            };
            unsafe { to.add(index).write(event) };
        }
    }
    result
}

unsafe fn control_process(arguments: [u64; 6]) -> u64 {
    /// Vectors of any length, signatures of pointers and tags of memory.
    const FOREIGN: [u64; 9] = [50, 51, 54, 55, 56, 60, 61, 63, 64];
    if FOREIGN.contains(&arguments[0]) {
        return INVALID;
    }
    unsafe { memory::call(libc::SYS_prctl, arguments) }
}

unsafe fn name_system(arguments: [u64; 6]) -> u64 {
    const MACHINE: &std::ffi::CStr = c"aarch64";
    let result = unsafe { memory::call(libc::SYS_uname, arguments) };
    if result == 0 {
        let name = arguments[0] as *mut libc::utsname;
        let text = MACHINE.to_bytes_with_nul();
        let to = unsafe { &raw mut (*name).machine }.cast::<u8>();
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len()) };
    }
    result
}

unsafe fn clone(thread: &mut Thread, arguments: [u64; 6]) -> u64 {
    const IS_THREAD: u64 = libc::CLONE_THREAD as u64;
    const SHARES_MEMORY: u64 = libc::CLONE_VM as u64;
    const SETS_STATE: u64 = libc::CLONE_SETTLS as u64;
    const TELLS_PARENT: u64 = libc::CLONE_PARENT_SETTID as u64;
    const TELLS_END: u64 = libc::CLONE_CHILD_CLEARTID as u64;
    let [flags, stack, parent_place, state, child_place, _] = arguments;
    if flags & IS_THREAD == 0 {
        let flags = flags & !(SHARES_MEMORY | SETS_STATE);
        let arguments = [flags, 0, parent_place, child_place, 0, 0];
        let result = unsafe { memory::call(libc::SYS_clone, arguments) };
        if result == 0 && stack != 0 {
            thread.cpu().x[rikka_arm64::Cpu::STACK] = stack;
        }
        return result;
    }
    let mut cpu = thread.cpu().clone();
    cpu.x[0] = 0;
    cpu.x[rikka_arm64::Cpu::STACK] = stack;
    if flags & SETS_STATE != 0 {
        cpu.thread = state;
    }
    let child = Child {
        cpu,
        number_place: if flags & TELLS_END != 0 { child_place } else { 0 },
    };
    let number = match thread.keep_child(&child) {
        Some(number) => Some(number),
        None => thread.during(Activity::Outside, |_| start(child)),
    };
    let Some(number) = number else {
        return AGAIN;
    };
    if flags & TELLS_PARENT != 0 {
        unsafe { (parent_place as *mut i32).write(number) };
    }
    number as u64
}

/// Starts a thread of the machine that goes on with a state, and returns its
/// number.
fn start(child: Child) -> Option<i32> {
    use std::sync::OnceLock;
    #[repr(C)]
    #[derive(Default)]
    struct Attributes {
        flags: u32,
        stack: u64,
        stack_len: u64,
        guard_len: u64,
        policy: i32,
        priority: i32,
        reserved: [u8; 16],
    }
    type Begin = Box<dyn FnOnce() + Send>;
    const DETACHED: u32 = 1;
    const STACK_LEN: u64 = 1 << 20;
    static FUNCTIONS: OnceLock<Option<(u64, u64)>> = OnceLock::new();
    let (create, begin) = (*FUNCTIONS.get_or_init(|| {
        let begin: Closure = Box::new(|frame| {
            let begin = unsafe { Box::from_raw(frame.whole[0] as *mut Begin) };
            begin();
            frame.whole[0] = 0;
        });
        let create = guest_symbol("/bionic/libc.so", "pthread_create")?;
        Some((create, closure_pointer(begin)?))
    }))?;
    let (started, starts) = channel();
    let work: Begin = Box::new(move || {
        started.send(number()).ok();
        run_child(child);
    });
    let work = Box::into_raw(Box::new(work));
    let attributes = Attributes {
        flags: DETACHED,
        stack_len: STACK_LEN,
        guard_len: 4096,
        ..Attributes::default()
    };
    let mut thread = 0_u64;
    let places = [&raw mut thread as u64, &raw const attributes as u64];
    let arguments = [places[0], places[1], begin, work as u64, 0, 0];
    if unsafe { call_guest(create, arguments) } as i32 != 0 {
        drop(unsafe { Box::from_raw(work) });
        return None;
    }
    starts.recv().ok()
}
