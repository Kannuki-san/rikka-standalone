use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Protect, User, allocate, call_function, driver_functions, windows_functions,
};
use rikka_nt_shared::Mutex;
use rikka_nt_win32k::{WM_WATCHED_GONE, open_taskbar};

use crate::icons::Icons;
use crate::order::Order;

const WM_COPYDATA: u32 = 0x004a;
const ORDER_FOR_ICON: u64 = 1;

const CLASSES: [&str; 2] = ["Shell_TrayWnd", "TrayNotifyWnd"];
const STYLE_POPUP: u64 = 0x8000_0000;
const STYLE_CHILD: u64 = 0x4000_0000;
const TOOL_WINDOW: u64 = 0x80;

static ICONS: Mutex<Option<Icons>> = Mutex::new(None);
static DEFAULT_PROCEDURE: OnceLock<u64> = OnceLock::new();

/// Runs as the taskbar in a process of its own, until the session ends.
#[must_use]
pub fn serve() -> u32 {
    match run() {
        Ok(()) => 0,
        Err(status) => {
            tracing::error!(%status, "taskbar failed");
            status.0
        }
    }
}

#[derive(Debug)]
struct Desk {
    next: u64,
}

impl Desk {
    fn put(&mut self, bytes: &[u8]) -> Result<u64, NtStatus> {
        let at = self.next;
        User::new(at).write_all(bytes)?;
        self.next = (at + bytes.len() as u64).next_multiple_of(16);
        Ok(at)
    }

    fn text(&mut self, text: &str) -> Result<u64, NtStatus> {
        let units = text.encode_utf16().chain([0]);
        self.put(&units.flat_map(u16::to_le_bytes).collect::<Vec<_>>())
    }
}

fn run() -> Result<(), NtStatus> {
    const DESK_LEN: usize = 0x1000;
    const CLASS_LEN: u32 = 80;
    const CLASS_WORDS: usize = 9;
    const MESSAGE_LEN: usize = 48;
    let names = [
        "RegisterClassExW",
        "CreateWindowExW",
        "DefWindowProcW",
        "GetMessageW",
        "DispatchMessageW",
    ];
    let [register, create, default, get, dispatch] = windows_functions("user32.dll", names)?;
    let _ = DEFAULT_PROCEDURE.set(default);
    let procedure = driver_functions(function_table! { TaskbarWindow => heard, })?[0];
    let mut desk = Desk {
        next: allocate(DESK_LEN, Protect::READ_WRITE)?.start as u64,
    };
    *ICONS.lock() = Some(Icons::new());
    let mut parent = 0;
    let mut taskbar = 0;
    for name in CLASSES {
        let name = desk.text(name)?;
        let mut words = [0u64; CLASS_WORDS + 1];
        words[0] = CLASS_LEN.into();
        words[1] = procedure;
        words[8] = name;
        let class = desk.put(&words.map(u64::to_le_bytes).concat())?;
        call_function(register, &[class])?;
        let (style, extended_style) = if parent == 0 {
            (STYLE_POPUP, TOOL_WINDOW)
        } else {
            (STYLE_CHILD, 0)
        };
        let arguments = [extended_style, name, 0, style, 0, 0, 0, 0, parent, 0, 0, 0];
        parent = call_function(create, &arguments)?;
        if parent == 0 {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        if taskbar == 0 {
            taskbar = parent;
        }
    }
    open_taskbar(taskbar as u32);
    let message = desk.put(&[0; MESSAGE_LEN])?;
    while call_function(get, &[message, 0, 0, 0])? as i32 > 0 {
        call_function(dispatch, &[message])?;
    }
    Ok(())
}

fn heard(window: u64, number: u32, wide: u64, long: u64) -> u64 {
    match number {
        WM_COPYDATA => obey(long).unwrap_or_default().into(),
        WM_WATCHED_GONE => {
            if let Some(icons) = &mut *ICONS.lock() {
                icons.window_gone(wide as u32);
            }
            0
        }
        _ => {
            let Some(default) = DEFAULT_PROCEDURE.get() else {
                return 0;
            };
            let arguments = [window, number.into(), wide, long];
            call_function(*default, &arguments).unwrap_or_default()
        }
    }
}

fn obey(data: u64) -> Result<bool, NtStatus> {
    const MOST: u64 = 0x1_0000;
    let [kind, len, at] = User::<[u64; 3]>::new(data).read()?;
    if kind != ORDER_FOR_ICON {
        return Ok(false);
    }
    let bytes = User::<u8>::new(at).read_all(u64::from(len as u32).min(MOST) as usize)?;
    let Some(order) = Order::read(&bytes) else {
        return Ok(false);
    };
    tracing::debug!(?order, "icon");
    let mut icons = ICONS.lock();
    Ok(icons.as_mut().is_some_and(|icons| icons.obey(&order)))
}
