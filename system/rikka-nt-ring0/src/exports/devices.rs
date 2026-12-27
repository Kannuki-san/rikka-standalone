use core::mem::size_of;
use core::ptr::NonNull;

use rikka_nt_executive::Tag;

use crate::deferred::{self, Call};
use crate::dispatcher::{self, Timer, kind};
use crate::driver::{Driver, UnicodeString};
use crate::io::{self, Device};
use crate::status::{INSUFFICIENT_RESOURCES, SUCCESS};
use crate::{log, memory, time};

const TAG: Tag = Tag(u32::from_le_bytes(*b"DevT"));

type TimerRoutine = unsafe extern "win64" fn(*mut Device, *mut u8);

struct DeviceTimer {
    timer: Timer,
    call: Call,
    device: *mut Device,
    routine: TimerRoutine,
    context: *mut u8,
}

unsafe extern "win64" fn on_second(_: *mut Call, timer: *mut u8, _: u64, _: u64) {
    let timer = timer.cast::<DeviceTimer>();
    unsafe { ((*timer).routine)((*timer).device, (*timer).context) };
}

pub(super) unsafe extern "win64" fn begin_timer(
    device: *mut Device,
    routine: TimerRoutine,
    context: *mut u8,
) -> u32 {
    unsafe {
        let place = io::timer_of(device).cast::<*mut DeviceTimer>();
        if (*place).is_null() {
            let Some(made) = memory::take(size_of::<DeviceTimer>(), TAG) else {
                return INSUFFICIENT_RESOURCES;
            };
            made.write_bytes(0, size_of::<DeviceTimer>());
            let timer = made.cast::<DeviceTimer>().as_ptr();
            Timer::begin(&raw mut (*timer).timer, kind::SYNCHRONIZATION_TIMER);
            Call::begin(&raw mut (*timer).call, on_second, timer.cast());
            place.write(timer);
        }
        let timer = place.read();
        (*timer).device = device;
        (*timer).routine = routine;
        (*timer).context = context;
    }
    SUCCESS
}

unsafe fn timer(device: *mut Device) -> Option<*mut DeviceTimer> {
    let timer = unsafe { io::timer_of(device).read() } as *mut DeviceTimer;
    (!timer.is_null()).then_some(timer)
}

pub(super) unsafe extern "win64" fn start_timer(device: *mut Device) {
    const SECOND: i64 = -10_000_000;
    const MILLISECONDS: u32 = 1000;
    unsafe {
        if let Some(timer) = timer(device) {
            let call = &raw mut (*timer).call;
            let due = time::due(SECOND);
            dispatcher::set_timer(&raw mut (*timer).timer, due, MILLISECONDS, call);
        }
    }
}

pub(super) unsafe extern "win64" fn stop_timer(device: *mut Device) {
    unsafe {
        if let Some(timer) = timer(device) {
            dispatcher::cancel_timer(&raw mut (*timer).timer);
            deferred::remove(&raw mut (*timer).call);
        }
    }
}

pub(crate) unsafe fn forget_timer(device: *mut Device) {
    unsafe {
        if let Some(timer) = timer(device) {
            stop_timer(device);
            deferred::flush();
            io::timer_of(device).write(0);
            memory::give_back(NonNull::new_unchecked(timer.cast()));
        }
    }
}

#[repr(C, align(16))]
struct LogEntry {
    source: *mut i16,
}

pub(super) unsafe extern "win64" fn allocate_log_entry(source: *mut i16, len: u8) -> *mut u8 {
    let whole = size_of::<LogEntry>() + usize::from(len);
    let Some(made) = memory::take(whole, TAG) else {
        return core::ptr::null_mut();
    };
    unsafe {
        made.write_bytes(0, whole);
        let made = made.cast::<LogEntry>();
        made.write(LogEntry { source });
        made.add(1).cast().as_ptr()
    }
}

unsafe fn entry_of(packet: *mut u8) -> NonNull<LogEntry> {
    unsafe { NonNull::new_unchecked(packet.cast::<LogEntry>().sub(1)) }
}

pub(super) unsafe extern "win64" fn free_log_entry(packet: *mut u8) {
    unsafe { memory::give_back(entry_of(packet).cast()) };
}

unsafe fn driver_of(source: *mut i16) -> Option<*mut Driver> {
    const DEVICE: i16 = 3;
    const DRIVER: i16 = 4;
    unsafe {
        match *source.as_ref()? {
            DEVICE => Some(Device::driver(source.cast())),
            DRIVER => Some(source.cast()),
            _ => None,
        }
    }
}

pub(super) unsafe extern "win64" fn write_log_entry(packet: *mut u8) {
    const CODE_AT: usize = 0xc;
    unsafe {
        let code = packet.add(CODE_AT).cast::<u32>().read_unaligned();
        let driver = driver_of(entry_of(packet).as_ref().source);
        let name = driver.map_or(UnicodeString::EMPTY, |driver| Driver::name(driver));
        log!("{name} reports error {code:#x}");
        free_log_entry(packet);
    }
}
