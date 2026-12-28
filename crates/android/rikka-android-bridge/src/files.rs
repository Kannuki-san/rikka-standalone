use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::Write as _;
use std::os::fd::{FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_arm64::CAPABILITIES;

use crate::foreign::{CONFIGURATION, FOLDER, PROGRAM, SYSTEM_FOLDER};
use crate::loader;

const OWN_PROGRAM: &str = "/proc/self/exe";
const RUNTIME: &str = "/system/bin/app_process64";
const CONFIGURATION_OF_LINKER: &str = "/system/etc/ld.config.arm64.txt";
const LIBRARIES: &str = "/system/lib64/";
const PROCESSORS: &str = "/proc/cpuinfo";
const STATUS: &str = "/proc/self/stat";
/// The names the bits of the capabilities have in the list of processors.
const FEATURES: [&str; 21] = [
    "fp", "asimd", "evtstrm", "aes", "pmull", "sha1", "sha2", "crc32", "atomics", "fphp",
    "asimdhp", "cpuid", "asimdrdm", "jscvt", "fcma", "lrcpc", "dcpop", "sha3", "sm3", "sm4",
    "asimddp",
];
/// Where the first of the numbers behind the name of a program is in its
/// status, and that of its stack.
const FIRST_FIELD: usize = 3;
const STACK_FIELD: usize = 28;

/// An address in the stack the first thread of the process has for ARM64.
static STACK: AtomicU64 = AtomicU64::new(0);

pub(crate) fn first_stack_is_at(address: u64) {
    STACK.store(address, Ordering::Relaxed);
}

/// What a program for ARM64 finds where it looks for a file.
pub(crate) enum Found {
    /// What this process does.
    Same,
    Other(CString),
    /// Something made up for it.
    Content(Vec<u8>),
}

pub(crate) unsafe fn find(path: *const libc::c_char) -> Found {
    if path.is_null() {
        return Found::Same;
    }
    let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
        return Found::Same;
    };
    let other = |path: String| CString::new(path).map_or(Found::Same, Found::Other);
    match path {
        OWN_PROGRAM if loader::is_ready() => other(RUNTIME.to_owned()),
        OWN_PROGRAM => other(format!("{FOLDER}/{PROGRAM}")),
        CONFIGURATION_OF_LINKER => other(format!("{FOLDER}/{CONFIGURATION}")),
        PROCESSORS => Found::Content(processors().into_bytes()),
        STATUS => status().map_or(Found::Same, |status| Found::Content(status.into_bytes())),
        path => {
            let Some(name) = path.strip_prefix(LIBRARIES) else {
                return Found::Same;
            };
            let folders = [SYSTEM_FOLDER, FOLDER].into_iter();
            let mut paths = folders.map(|folder| format!("{folder}/{name}"));
            let exists = |path: &String| Path::new(path).is_file();
            paths.find(exists).map_or(Found::Same, other)
        }
    }
}

/// Puts a text into a file nobody else sees.
pub(crate) fn make_file(content: &[u8]) -> Option<i32> {
    let file = unsafe { libc::memfd_create(c"content".as_ptr(), libc::MFD_CLOEXEC) };
    if file < 0 {
        return None;
    }
    let mut file = File::from(unsafe { OwnedFd::from_raw_fd(file) });
    file.write_all(content).ok()?;
    std::io::Seek::rewind(&mut file).ok()?;
    Some(file.into_raw_fd())
}

fn processors() -> String {
    let count = std::thread::available_parallelism().map_or(1, usize::from);
    let features: Vec<&str> = (0..)
        .zip(FEATURES)
        .filter(|(bit, _)| CAPABILITIES >> bit & 1 != 0)
        .map(|(_, name)| name)
        .collect();
    let features = features.join(" ");
    let mut text = String::new();
    for number in 0..count {
        text += &format!(
            "processor\t: {number}\nBogoMIPS\t: 100.00\nFeatures\t: {features}\n\
             CPU implementer\t: 0x41\nCPU architecture: 8\nCPU variant\t: 0x1\n\
             CPU part\t: 0xd0c\nCPU revision\t: 1\n\n"
        );
    }
    text
}

/// The status of this process, with the stack where programs for ARM64 look
/// for it.
fn status() -> Option<String> {
    let stack = match STACK.load(Ordering::Relaxed) {
        0 => return None,
        stack => stack,
    };
    let status = fs::read_to_string(STATUS).ok()?;
    let (name, rest) = status.rsplit_once(") ")?;
    let mut fields: Vec<String> = rest.split(' ').map(str::to_owned).collect();
    *fields.get_mut(STACK_FIELD - FIRST_FIELD)? = stack.to_string();
    Some(format!("{name}) {}", fields.join(" ")))
}
