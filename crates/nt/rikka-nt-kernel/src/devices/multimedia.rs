use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;

use super::{Control, Device, Opening};
use crate::io::{Progress, Request};
use crate::process::Process;
use crate::text::from_utf16_bytes_lossy;
use crate::thread::Thread;

const GROUP: u32 = 1;

mod code {
    pub(super) const SET_PRIORITY: u32 = 0x22_2003;
    pub(super) const RESPONSIVENESS: u32 = 0x22_2007;
    pub(super) const GROUP_OF_THREAD: u32 = 0x22_200f;
    pub(super) const VALUE_OF_GROUP: u32 = 0x22_2013;
    pub(super) const YIELD: u32 = 0x22_2017;
    pub(super) const DO_NOT_YIELD: u32 = 0x22_201b;
}

#[derive(Debug)]
struct Group;

impl Device for Group {
    fn control(&self, call: Control, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        control(&call)
    }
}

#[derive(Debug)]
struct Urgent {
    thread: Arc<Thread>,
    priority: i32,
    is_over: Mutex<bool>,
}

impl Device for Urgent {
    fn control(&self, call: Control, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        if call.code != code::SET_PRIORITY {
            return control(&call);
        }
        let change = call
            .input
            .first_chunk()
            .ok_or(NtStatus::INVALID_PARAMETER)?;
        let change = i32::from_le_bytes(*change);
        let is_over = self.is_over.lock();
        if !*is_over {
            self.thread.boost(Some(self.priority + change));
        }
        Ok(Progress::done(Vec::new()))
    }

    fn close(&self) {
        *self.is_over.lock() = true;
        self.thread.boost(None);
    }
}

fn control(call: &Control) -> Result<Progress, NtStatus> {
    const LEFT_TO_OTHERS: u32 = 20;
    let answer = match call.code {
        code::RESPONSIVENESS => LEFT_TO_OTHERS,
        code::GROUP_OF_THREAD | code::VALUE_OF_GROUP => GROUP,
        code::YIELD | code::DO_NOT_YIELD => return Ok(Progress::done(Vec::new())),
        _ => return Err(NtStatus::INVALID_DEVICE_REQUEST),
    };
    Ok(Progress::done(answer.to_le_bytes().to_vec()))
}

fn priority_of(task: &str) -> i32 {
    const HIGHEST: i32 = 2;
    const CRITICAL: i32 = 15;
    match task.to_ascii_lowercase().as_str() {
        "audio" | "pro audio" | "capture" | "playback" => CRITICAL,
        _ => HIGHEST,
    }
}

pub(super) fn open(name: &str, opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
    const TASK_AT: usize = 7;
    const TASK_LEN: usize = 128;
    match name {
        "taskindex" => Ok(Arc::new(Group)),
        "threadclient" => {
            let request = opening.attribute("").ok_or(NtStatus::INVALID_PARAMETER)?;
            let task = request
                .get(TASK_AT..TASK_AT + TASK_LEN)
                .ok_or(NtStatus::INVALID_PARAMETER)?;
            let task = from_utf16_bytes_lossy(task);
            let priority = priority_of(task.split('\0').next().unwrap_or_default());
            let thread = Process::current().threads.current()?;
            thread.boost(Some(priority));
            Ok(Arc::new(Urgent {
                thread,
                priority,
                is_over: Mutex::new(false),
            }))
        }
        _ => Err(NtStatus::OBJECT_NAME_NOT_FOUND),
    }
}
