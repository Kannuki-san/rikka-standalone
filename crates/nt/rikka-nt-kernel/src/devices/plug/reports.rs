use std::collections::VecDeque;
use std::sync::{Arc, Weak};

use rikka_gamepad::Pad;
use rikka_nt_abi::NtStatus;
use rikka_nt_hid::{REPORT_LEN, report};
use rikka_nt_shared::Mutex;

use crate::devices::{Control, Device};
use crate::hardware::{Follower, Gamepad, MAKER, NAME, PRODUCT, VENDOR, VERSION, preparsed};
use crate::io::{Progress, Request};
use crate::text::to_utf16_bytes;

mod code {
    const fn of(number: u32, method: u32) -> u32 {
        const KEYBOARD: u32 = 0xb;
        KEYBOARD << 16 | number << 2 | method
    }
    const BUFFERED: u32 = 0;
    const IN: u32 = 1;
    const OUT: u32 = 2;
    const NEITHER: u32 = 3;

    pub(super) const POLL_FREQUENCY: u32 = of(102, BUFFERED);
    pub(super) const SET_POLL_FREQUENCY: u32 = of(103, BUFFERED);
    pub(super) const BUFFER_COUNT: u32 = of(104, BUFFERED);
    pub(super) const SET_BUFFER_COUNT: u32 = of(105, BUFFERED);
    pub(super) const INFORMATION: u32 = of(106, BUFFERED);
    pub(super) const DESCRIPTOR: u32 = of(100, NEITHER);
    pub(super) const FLUSH: u32 = of(101, NEITHER);
    pub(super) const SET_FEATURE: u32 = of(100, IN);
    pub(super) const SET_OUTPUT: u32 = of(101, IN);
    pub(super) const FEATURE: u32 = of(100, OUT);
    pub(super) const INPUT: u32 = of(104, OUT);
    pub(super) const MAKER: u32 = of(110, OUT);
    pub(super) const PRODUCT: u32 = of(111, OUT);
    pub(super) const SERIAL: u32 = of(112, OUT);
}

const FILE_DEVICE_KEYBOARD: u32 = 0xb;
const FEWEST_KEPT: usize = 2;
const USUAL_KEPT: usize = 32;
const MOST_KEPT: usize = 512;

#[derive(Debug)]
struct Queue {
    reports: VecDeque<[u8; REPORT_LEN]>,
    readers: VecDeque<Arc<Request>>,
    limit: usize,
}

#[derive(Debug)]
pub(super) struct Reports {
    gamepad: Arc<Gamepad>,
    queue: Mutex<Queue>,
}

fn fitting(bytes: Vec<u8>, capacity: usize) -> Result<Progress, NtStatus> {
    if capacity < bytes.len() {
        return Err(NtStatus::INVALID_BUFFER_SIZE);
    }
    Ok(Progress::done(bytes))
}

impl Reports {
    pub(super) fn open(gamepad: Arc<Gamepad>) -> Arc<Self> {
        let opened = Arc::new(Self {
            gamepad: gamepad.clone(),
            queue: Mutex::new(Queue {
                reports: VecDeque::new(),
                readers: VecDeque::new(),
                limit: USUAL_KEPT,
            }),
        });
        let follower: Weak<dyn Follower> = Arc::downgrade(&opened) as _;
        gamepad.follow(follower);
        opened
    }

    fn set_limit(&self, input: &[u8]) -> Result<Progress, NtStatus> {
        let count = input.first_chunk().map(|count| u32::from_le_bytes(*count));
        match count.map(|count| count as usize) {
            Some(count @ FEWEST_KEPT..=MOST_KEPT) => {
                self.queue.lock().limit = count;
                Ok(Progress::done(Vec::new()))
            }
            _ => Err(NtStatus::INVALID_PARAMETER),
        }
    }
}

impl Follower for Reports {
    fn moved(&self, _gamepad: &Gamepad, pad: &Pad) {
        let report = report(pad);
        let reader = {
            let mut queue = self.queue.lock();
            let waiting = std::iter::from_fn(|| queue.readers.pop_front());
            match { waiting }.find(|reader| reader.claim()) {
                Some(reader) => reader,
                None => {
                    if queue.reports.len() >= queue.limit {
                        queue.reports.pop_front();
                    }
                    queue.reports.push_back(report);
                    return;
                }
            }
        };
        reader.complete(NtStatus::SUCCESS, &report);
    }

    fn left(&self) {
        let readers = std::mem::take(&mut self.queue.lock().readers);
        for reader in readers {
            reader.finish(Err(NtStatus::DEVICE_NOT_CONNECTED));
        }
    }
}

impl Device for Reports {
    fn kind(&self) -> u32 {
        FILE_DEVICE_KEYBOARD
    }

    fn instance(&self) -> Option<String> {
        let [_, reports] = self.gamepad.ids();
        Some(reports)
    }

    fn control(&self, call: Control, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        const POLLED_EACH: u32 = 0;
        let text = |text: &str| to_utf16_bytes(&format!("{text}\0"));
        let bytes = match call.code {
            code::INFORMATION => {
                let mut bytes = (preparsed().len() as u32).to_le_bytes().to_vec();
                bytes.extend([0; 2]);
                for half in [VENDOR, PRODUCT, VERSION] {
                    bytes.extend(half.to_le_bytes());
                }
                bytes
            }
            code::DESCRIPTOR => preparsed().to_vec(),
            code::INPUT => report(&self.gamepad.state()?.0).to_vec(),
            code::BUFFER_COUNT => (self.queue.lock().limit as u32).to_le_bytes().to_vec(),
            code::SET_BUFFER_COUNT => return self.set_limit(&call.input),
            code::POLL_FREQUENCY => POLLED_EACH.to_le_bytes().to_vec(),
            code::SET_POLL_FREQUENCY => Vec::new(),
            code::FLUSH => {
                self.queue.lock().reports.clear();
                Vec::new()
            }
            code::MAKER => text(MAKER),
            code::PRODUCT => text(NAME),
            code::SERIAL | code::FEATURE | code::SET_FEATURE | code::SET_OUTPUT => {
                return Err(NtStatus::INVALID_PARAMETER);
            }
            _ => return Err(NtStatus::INVALID_DEVICE_REQUEST),
        };
        fitting(bytes, call.capacity)
    }

    fn read(&self, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        if request.capacity() < REPORT_LEN {
            return Err(NtStatus::INVALID_BUFFER_SIZE);
        }
        self.gamepad.state()?;
        let mut queue = self.queue.lock();
        if let Some(report) = queue.reports.pop_front() {
            return Ok(Progress::done(report.to_vec()));
        }
        request.defer();
        queue.readers.push_back(request.clone());
        Ok(Progress::Pending)
    }
}
