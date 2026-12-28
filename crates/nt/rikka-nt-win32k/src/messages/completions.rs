use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_kernel::subsystem::{Completion, CompletionPort, ObjectRef, User, thread_environment};
use rikka_nt_shared::Mutex;

use super::{Message, Queue, WM_DISPATCH_NOTIFY};

const PORT_ACCESS: u32 = 0x001f_0003;
const WINDOW_LIMIT: usize = 2;
const LISTS: u64 = 0x9e8;
const FIRST_LIST: u64 = 8;

const HAS_COMPLETIONS: u64 = 1;

#[derive(Debug)]
pub(crate) struct Completions {
    port: CompletionPort,
    handle: Handle,
    windows: Mutex<[u32; WINDOW_LIMIT]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    IsTold,
    NoPlace,
}

impl Completions {
    pub(super) fn new() -> Result<Self, NtStatus> {
        let port = CompletionPort::default();
        Ok(Self {
            handle: port.object().open(PORT_ACCESS),
            port,
            windows: Mutex::new([0; WINDOW_LIMIT]),
        })
    }

    pub(crate) fn handle(&self) -> Handle {
        self.handle
    }

    pub(super) fn port(&self) -> &ObjectRef {
        self.port.object()
    }

    pub(crate) fn add(&self, window: u32) -> Result<u32, Refusal> {
        let mut windows = self.windows.lock();
        if windows.contains(&window) {
            return Err(Refusal::IsTold);
        }
        let free = windows.iter().position(|known| *known == 0);
        let free = free.ok_or(Refusal::NoPlace)?;
        windows[free] = window;
        Ok(free as u32)
    }

    pub(super) fn forget(&self, window: u32) {
        for known in self.windows.lock().iter_mut() {
            if *known == window {
                *known = 0;
            }
        }
    }

    pub(crate) fn number_of(&self, window: u32) -> Option<usize> {
        self.windows
            .lock()
            .iter()
            .position(|known| *known == window && window != 0)
    }

    pub(crate) fn collect(&self, queue: &Queue, asking: Option<usize>) {
        while let Some(Completion { key, context }) = self.port.take() {
            let number = context as usize;
            let window = self.windows.lock().get(number).copied().unwrap_or(0);
            if window == 0 {
                tracing::debug!(context, "completion for no window");
                continue;
            }
            match chain(key, context) {
                Ok(was_empty) if was_empty && asking != Some(number) => {
                    queue.post(Message::new(window, WM_DISPATCH_NOTIFY, HAS_COMPLETIONS, 0));
                }
                Ok(_) => {}
                Err(status) => tracing::warn!(%status, "failed to hand over completion"),
            }
        }
    }
}

fn chain(entry: u64, list: u64) -> Result<bool, NtStatus> {
    let lists: u64 = User::new(thread_environment() + LISTS).read()?;
    let head = User::<u64>::new(lists + FIRST_LIST + list * size_of::<u64>() as u64);
    let first = head.read()?;
    User::new(entry).write(first)?;
    head.write(entry)?;
    Ok(first == 0)
}
