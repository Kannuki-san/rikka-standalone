use std::cell::RefCell;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};

const COUNT: usize = 4;
const CONTROL: usize = 5;

pub(super) const ON_RETURN: u64 = COUNT as u64;

#[derive(Debug, Default)]
#[repr(C)]
struct Attributes {
    kind: u32,
    len: u32,
    config: u64,
    sample_period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup_events: u32,
    breakpoint_kind: u32,
    address: u64,
    breakpoint_len: u64,
    unused: [u64; 6],
    signal_data: u64,
}

const _: () = assert!(size_of::<Attributes>() == 128);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    Execute,
    Write,
    ReadOrWrite,
}

impl Reason {
    fn from_bits(bits: u64) -> Option<Self> {
        match bits & 3 {
            0 => Some(Self::Execute),
            1 => Some(Self::Write),
            3 => Some(Self::ReadOrWrite),
            _ => None,
        }
    }

    fn code(self) -> u32 {
        match self {
            Self::Execute => 4,
            Self::Write => 2,
            Self::ReadOrWrite => 3,
        }
    }
}

fn watch_address(address: u64, reason: Reason, len: u64, data: u64) -> io::Result<OwnedFd> {
    const BREAKPOINT: u32 = 5;
    const EXCLUDES_KERNEL: u64 = 1 << 5;
    const EXCLUDES_HYPERVISOR: u64 = 1 << 6;
    const ENDS_ON_EXEC: u64 = 1 << 36;
    const SIGNALS: u64 = 1 << 37;
    const CLOSE_ON_EXEC: libc::c_ulong = 1 << 3;
    let attributes = Attributes {
        kind: BREAKPOINT,
        len: size_of::<Attributes>() as u32,
        sample_period: 1,
        flags: EXCLUDES_KERNEL | EXCLUDES_HYPERVISOR | ENDS_ON_EXEC | SIGNALS,
        breakpoint_kind: reason.code(),
        address,
        breakpoint_len: len,
        signal_data: data,
        ..Attributes::default()
    };
    let (own_thread, any_processor, no_group) = (0, -1, -1);
    let file = unsafe {
        libc::syscall(
            libc::SYS_perf_event_open,
            &raw const attributes,
            own_thread,
            any_processor,
            no_group,
            CLOSE_ON_EXEC,
        )
    };
    if file < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(file as i32) })
}

#[derive(Debug)]
struct Watched {
    file: OwnedFd,
    hits: u64,
}

impl Watched {
    fn was_hit(&mut self) -> bool {
        let mut hits = [0; size_of::<u64>()];
        let read = rustix::io::read(&self.file, &mut hits);
        let hits = u64::from_ne_bytes(hits);
        read.is_ok() && std::mem::replace(&mut self.hits, hits) != hits
    }
}

thread_local! {
    static WATCHED: RefCell<[Option<Watched>; COUNT]> = const { RefCell::new([const { None }; COUNT]) };
    static RETURN: RefCell<Option<OwnedFd>> = const { RefCell::new(None) };
}

pub(crate) fn watch(registers: [u64; 6]) {
    tracing::debug!(
        thread = crate::thread::current_thread_id() / 8,
        registers = format_args!("{registers:x?}"),
        "watching addresses"
    );
    let control = registers[CONTROL];
    WATCHED.with_borrow_mut(|watched| {
        for (index, slot) in watched.iter_mut().enumerate() {
            *slot = None;
            let is_enabled = control >> (2 * index) & 3 != 0;
            let details = control >> (16 + 4 * index);
            let Some(reason) = Reason::from_bits(details).filter(|_| is_enabled) else {
                continue;
            };
            let len = match (reason, details >> 2 & 3) {
                (Reason::Execute, _) | (_, 2) => 8,
                (_, len) => len + 1,
            };
            match watch_address(registers[index], reason, len, index as u64) {
                Ok(file) => *slot = Some(Watched { file, hits: 0 }),
                Err(error) => tracing::warn!("failed to set hardware breakpoint: {error}"),
            }
        }
    });
}

pub(super) fn hits() -> u64 {
    WATCHED.with_borrow_mut(|watched| {
        let watched = watched.iter_mut().enumerate();
        watched.fold(0, |hits, (index, watched)| {
            let was_hit = watched.as_mut().is_some_and(Watched::was_hit);
            hits | u64::from(was_hit) << index
        })
    })
}

pub(super) fn stop_at(address: u64) {
    match watch_address(address, Reason::Execute, 8, ON_RETURN) {
        Ok(file) => RETURN.set(Some(file)),
        Err(error) => tracing::warn!("failed to step over translation: {error}"),
    }
}

pub(super) fn forget_stop() {
    RETURN.set(None);
}
