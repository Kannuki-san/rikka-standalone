use rikka_nt_abi::{Guid, Plain};
use rikka_nt_kernel::subsystem::{InputDevice, User, device_interfaces, gamepads, set_last_error};

use super::session;
use crate::raw::{
    DeviceKind, Header, KEYBOARD_HANDLE, MOUSE_HANDLE, Report, Subscription, gamepad_handle,
};
use crate::text::write_terminated;
use crate::threads;

const FAILED: u32 = u32::MAX;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

fn refused(error: u32) -> u32 {
    set_last_error(error);
    FAILED
}

fn hand_out(bytes: &[u8], to: User<u8>, len: User<u32>) -> u32 {
    let Ok(room) = len.read() else {
        return refused(ERROR_INVALID_PARAMETER);
    };
    let needed = bytes.len() as u32;
    if to.is_null() {
        return match len.write(needed) {
            Ok(()) => 0,
            Err(_) => refused(ERROR_INVALID_PARAMETER),
        };
    }
    if room < needed {
        let _ = len.write(needed);
        return refused(ERROR_INSUFFICIENT_BUFFER);
    }
    match to.write_all(bytes) {
        Ok(()) => needed,
        Err(_) => refused(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn subscribe(wanted: User<Subscription>, count: u32, len: u32) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let wanted = wanted.read_all(count as usize);
    let (Ok(wanted), true) = (wanted, len as usize == size_of::<Subscription>()) else {
        set_last_error(ERROR_INVALID_PARAMETER);
        return false;
    };
    for subscription in wanted {
        session.input.subscriptions.change(subscription);
    }
    true
}

pub(super) fn subscriptions(to: User<Subscription>, count: User<u32>, _len: u32) -> u32 {
    let own = session().map_or_else(Vec::new, |session| session.input.subscriptions.own());
    let Ok(room) = count.read() else {
        return refused(ERROR_INVALID_PARAMETER);
    };
    if to.is_null() || room < own.len() as u32 {
        let _ = count.write(own.len() as u32);
        return if to.is_null() {
            0
        } else {
            refused(ERROR_INSUFFICIENT_BUFFER)
        };
    }
    match to.write_all(&own) {
        Ok(()) => own.len() as u32,
        Err(_) => refused(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn report(handle: u64, what: u32, to: User<u8>, len: User<u32>, _header: u32) -> u32 {
    const WHOLE: u32 = 0x1000_0003;
    const HEADER: u32 = 0x1000_0005;
    let thread = session().and_then(|session| threads::current(session).ok());
    let Some(report) = thread.and_then(|thread| thread.reports.lock().get(handle)) else {
        return refused(ERROR_INVALID_HANDLE);
    };
    match what {
        WHOLE => hand_out(&report.bytes(), to, len),
        HEADER => hand_out(&crate::messages::bytes_of(&report.header()), to, len),
        _ => refused(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn waiting_reports(to: User<u8>, len: User<u32>, _header: u32) -> u32 {
    const BLOCK: usize = 8;
    const LONGEST: u32 = size_of::<Header>() as u32 + 24;
    let thread = session().and_then(|session| threads::current(session).ok());
    let (Some(thread), Ok(room)) = (thread, len.read()) else {
        return refused(ERROR_INVALID_PARAMETER);
    };
    if to.is_null() {
        return match len.write(LONGEST) {
            Ok(()) => 0,
            Err(_) => refused(ERROR_INVALID_PARAMETER),
        };
    }
    let mut left = room as usize;
    let taken = thread.queue.take_reports(|report: &Report| {
        let needed = report.bytes().len().next_multiple_of(BLOCK);
        let fits = needed <= left;
        if fits {
            left -= needed;
        }
        fits
    });
    let mut bytes = Vec::new();
    for report in &taken {
        bytes.extend(report.bytes());
        bytes.resize(bytes.len().next_multiple_of(BLOCK), 0);
    }
    match to.write_all(&bytes) {
        Ok(()) => taken.len() as u32,
        Err(_) => refused(ERROR_INVALID_PARAMETER),
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Listed {
    device: u64,
    kind: u32,
    _padding: u32,
}

unsafe impl Plain for Listed {}

pub(super) fn devices(to: User<Listed>, count: User<u32>, _len: u32) -> u32 {
    let gamepads = gamepads()
        .into_iter()
        .map(|gamepad| (gamepad_handle(gamepad.number), DeviceKind::Other));
    let all: Vec<Listed> = [
        (MOUSE_HANDLE, DeviceKind::Mouse),
        (KEYBOARD_HANDLE, DeviceKind::Keyboard),
    ]
    .into_iter()
    .chain(gamepads)
    .map(|(device, kind)| Listed {
        device,
        kind: kind as u32,
        _padding: 0,
    })
    .collect();
    let Ok(room) = count.read() else {
        return refused(ERROR_INVALID_PARAMETER);
    };
    let known = all.len() as u32;
    if to.is_null() {
        return if count.write(known).is_ok() {
            0
        } else {
            FAILED
        };
    }
    if room < known {
        let _ = count.write(known);
        return refused(ERROR_INSUFFICIENT_BUFFER);
    }
    match to.write_all(&all) {
        Ok(()) => known,
        Err(_) => refused(ERROR_INVALID_PARAMETER),
    }
}

fn hand_out_name(name: &str, to: User<u8>, len: User<u32>) -> u32 {
    let needed = name.len() as u32 + 1;
    let Ok(room) = len.read() else {
        return refused(ERROR_INVALID_PARAMETER);
    };
    if to.is_null() || room < needed {
        let _ = len.write(needed);
        return if to.is_null() {
            0
        } else {
            refused(ERROR_INSUFFICIENT_BUFFER)
        };
    }
    match write_terminated(to.address(), room as usize, name, false) {
        Ok(_) => needed,
        Err(_) => refused(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn device_information(device: u64, what: u32, to: User<u8>, len: User<u32>) -> u32 {
    const PREPARSED: u32 = 0x2000_0005;
    const NAME: u32 = 0x2000_0007;
    const INFORMATION: u32 = 0x2000_000b;
    const MICE: Guid = Guid::new("378de44c-56ef-11d1-bc8c-00a0c91405dd");
    const KEYBOARDS: Guid = Guid::new("884b96c3-56ef-11d1-bc8c-00a0c91405dd");
    const LEN: u32 = 32;
    const BUTTONS: u32 = 5;
    const RATE: u32 = 125;
    const ENHANCED_KEYBOARD: u32 = 4;
    let first = |class| device_interfaces(class).into_iter().next();
    let (name, words, preparsed): (_, [u32; 8], &[u8]) = match device {
        MOUSE_HANDLE => (first(MICE), [LEN, 0, 0x100, BUTTONS, RATE, 0, 0, 0], &[]),
        KEYBOARD_HANDLE => (
            first(KEYBOARDS),
            [LEN, 1, ENHANCED_KEYBOARD, 0, 1, 12, 3, 101],
            &[],
        ),
        _ => {
            let gamepads = gamepads();
            let is_it = |known: &&InputDevice| gamepad_handle(known.number) == device;
            let Some(gamepad) = gamepads.iter().find(is_it) else {
                return refused(ERROR_INVALID_HANDLE);
            };
            let [vendor, product, version] = gamepad.identity.map(u32::from);
            let [page, usage] = gamepad.usage.map(u32::from);
            (
                Some(gamepad.path.clone()),
                [LEN, 2, vendor, product, version, usage << 16 | page, 0, 0],
                gamepad.preparsed,
            )
        }
    };
    match what {
        NAME => hand_out_name(&name.unwrap_or_default(), to, len),
        INFORMATION => {
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            hand_out(&bytes, to, len)
        }
        PREPARSED if !preparsed.is_empty() => hand_out(preparsed, to, len),
        _ => {
            let _ = len.write(0);
            0
        }
    }
}
