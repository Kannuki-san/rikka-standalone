use std::sync::OnceLock;

use rikka_nt_com::{Guid, HResult, Held, Outcome, Scratch, status_of};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{DriverFunction, User, Width, call_function, windows_functions};

pub(crate) const INSPECTABLE: Guid = Guid::new("af86e2e0-b12d-4c6a-9c5a-d7aa65101e90");

const NAMES: [&str; 7] = [
    "Windows.UI.Notifications.ToastNotificationManager",
    "Windows.UI.Notifications.ToastNotificationManagerForUser",
    "Windows.UI.Notifications.ToastNotifier",
    "Windows.UI.Notifications.ToastNotification",
    "Windows.UI.Notifications.ToastNotificationHistory",
    "Windows.UI.Notifications.ToastActivatedEventArgs",
    "Windows.UI.Notifications.ToastDismissedEventArgs",
];
pub(crate) const MANAGER: usize = 0;
pub(crate) const MANAGER_FOR_USER: usize = 1;
pub(crate) const NOTIFIER: usize = 2;
pub(crate) const NOTIFICATION: usize = 3;
pub(crate) const HISTORY: usize = 4;
pub(crate) const ACTIVATED: usize = 5;
pub(crate) const DISMISSED: usize = 6;

pub(crate) fn methods<const CLASS: usize>(own: &[DriverFunction]) -> Vec<DriverFunction> {
    let common = function_table! {
        GetIids => interfaces,
        GetRuntimeClassName => class_name::<CLASS>,
        GetTrustLevel => trust,
    };
    [common, own].concat()
}

fn interfaces(_this: u64, count: User<u32>, to: User<u64>) -> u32 {
    let done = || {
        count.write(0)?;
        Width::of_process().write(to.address(), 0)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn class_name<const CLASS: usize>(_this: u64, to: User<u64>) -> u32 {
    status_of(give_text(NAMES[CLASS], to))
}

fn trust(_this: u64, to: User<u32>) -> u32 {
    const PARTIAL_TRUST: u32 = 1;
    status_of(
        to.write(PARTIAL_TRUST)
            .map(|()| HResult::OK)
            .map_err(HResult::from),
    )
}

#[derive(Clone, Copy, Debug)]
struct Texts {
    create: u64,
    buffer: u64,
    delete: u64,
}

fn texts() -> Outcome<Texts> {
    static FOUND: OnceLock<Texts> = OnceLock::new();
    if let Some(found) = FOUND.get() {
        return Ok(*found);
    }
    let names = [
        "WindowsCreateString",
        "WindowsGetStringRawBuffer",
        "WindowsDeleteString",
    ];
    let [create, buffer, delete] = windows_functions("combase.dll", names)?;
    Ok(*FOUND.get_or_init(|| Texts {
        create,
        buffer,
        delete,
    }))
}

pub(crate) fn give_text(text: &str, to: User<u64>) -> Outcome {
    if to.is_null() {
        return Err(HResult::POINTER);
    }
    let units: Vec<u16> = text
        .encode_utf16()
        .take(Scratch::LEN / size_of::<u16>())
        .collect();
    let scratch = Scratch::new()?;
    scratch.slot::<u16>(0).write_all(&units)?;
    let arguments = [
        scratch.slot::<u16>(0).address(),
        units.len() as u64,
        to.address(),
    ];
    let result = HResult(call_function(texts()?.create, &arguments)? as u32);
    if result.is_failure() {
        return Err(result);
    }
    Ok(HResult::OK)
}

pub(crate) fn text_of(handle: u64) -> Outcome<String> {
    if handle == 0 {
        return Ok(String::new());
    }
    let scratch = Scratch::new()?;
    let len = scratch.put(&[0; 4])?;
    let at = call_function(texts()?.buffer, &[handle, len])?;
    let len: u32 = User::new(len).read()?;
    let units = User::<u16>::new(at).read_all(len as usize)?;
    Ok(String::from_utf16_lossy(&units))
}

pub(crate) fn text_from(object: &Held, method: usize) -> Outcome<String> {
    let scratch = Scratch::new()?;
    let at = scratch.put(&[0; 8])?;
    object.call(method, &[at])?;
    let handle = Width::of_process().read(at)?;
    let text = text_of(handle);
    call_function(texts()?.delete, &[handle])?;
    text
}
