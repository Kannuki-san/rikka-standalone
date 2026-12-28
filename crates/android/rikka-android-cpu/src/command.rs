use std::fs;
use std::io;
use std::ops::Range;

const NO_FILE: u32 = u32::MAX;
/// Where the numbers this needs stand behind the name in `/proc/self/stat`.
const START_CODE: usize = 23;
const END_CODE: usize = 24;
const START_STACK: usize = 25;
const START_DATA: usize = 42;
const END_DATA: usize = 43;
const START_BREAK: usize = 44;

/// `struct prctl_mm_map` of the kernel.
#[repr(C)]
#[derive(Debug, Default)]
struct MemoryMap {
    start_code: u64,
    end_code: u64,
    start_data: u64,
    end_data: u64,
    start_break: u64,
    end_break: u64,
    start_stack: u64,
    arguments: [u64; 2],
    environment: [u64; 2],
    auxiliary: u64,
    auxiliary_len: u32,
    program_file: u32,
}

/// Lets others see the command and the environment of the program instead of
/// those this process was started with. The program may change them in place.
pub(crate) fn show_command(arguments: Range<u64>, environment: Range<u64>) -> io::Result<()> {
    let state = fs::read_to_string("/proc/self/stat")?;
    let numbers: Vec<u64> = state
        .rsplit_once(')')
        .map(|(_, rest)| rest.split_whitespace())
        .into_iter()
        .flatten()
        .map(|number| number.parse().unwrap_or(0))
        .collect();
    let number = |index: usize| numbers.get(index).copied().unwrap_or(0);
    let map = MemoryMap {
        start_code: number(START_CODE),
        end_code: number(END_CODE),
        start_data: number(START_DATA),
        end_data: number(END_DATA),
        start_break: number(START_BREAK),
        end_break: unsafe { libc::syscall(libc::SYS_brk, 0) } as u64,
        start_stack: number(START_STACK),
        arguments: [arguments.start, arguments.end],
        environment: [environment.start, environment.end],
        auxiliary: 0,
        auxiliary_len: 0,
        program_file: NO_FILE,
    };
    let done = unsafe {
        libc::prctl(
            libc::PR_SET_MM,
            libc::PR_SET_MM_MAP,
            &raw const map,
            size_of::<MemoryMap>(),
            0,
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
