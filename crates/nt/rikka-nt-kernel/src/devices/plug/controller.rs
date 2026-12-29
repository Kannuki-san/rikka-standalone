use std::sync::{Arc, Weak};

use rikka_gamepad::{Button, Pad};
use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;

use super::input::Input;
use crate::devices::{Control, Device};
use crate::hardware::{Follower, Gamepad, PRODUCT, VENDOR, VERSION};
use crate::io::{Progress, Request};
use crate::services::Fields;

mod code {
    pub(super) const INFORMATION: u32 = 0x8000_6000;
    pub(super) const SET_STATE: u32 = 0x8000_a010;
    pub(super) const POWER_OFF: u32 = 0x8000_a01c;
    pub(super) const CAPABILITIES: u32 = 0x8000_e004;
    pub(super) const LIGHTS: u32 = 0x8000_e008;
    pub(super) const STATE: u32 = 0x8000_e00c;
    pub(super) const WAIT_FOR_GUIDE: u32 = 0x8000_e014;
    pub(super) const BATTERY: u32 = 0x8000_e018;
    pub(super) const AUDIO: u32 = 0x8000_e020;
    pub(super) const WAIT_FOR_INPUT: u32 = 0x8000_e3ac;
}

const ANSWERS: u16 = 0x0103;
const FIRST: u16 = 0x0100;
const IS_CONNECTED: u8 = 1;
const NO_AUDIO: u8 = 0xff;
const GAMEPAD: u8 = 1;

#[derive(Debug)]
struct Waiting {
    request: Arc<Request>,
    is_for_guide: bool,
}

#[derive(Debug)]
pub(super) struct Controller {
    gamepad: Arc<Gamepad>,
    waiting: Mutex<Vec<Waiting>>,
}

fn put_pad(fields: Fields, pad: &Pad) -> Fields {
    let [left, right] = pad.triggers;
    let sticks = [pad.left, pad.right].concat();
    let mut bytes = pad.buttons.to_le_bytes().to_vec();
    bytes.extend([left, right]);
    bytes.extend(sticks.into_iter().flat_map(i16::to_le_bytes));
    fields.bytes(&bytes)
}

fn state(pad: &Pad, stamp: u32) -> Vec<u8> {
    const LEN: usize = 0x1d;
    const REPORT_KIND: u8 = 0;
    const REPORT_LEN: u8 = 0x14;
    let head = Fields::default()
        .short(ANSWERS)
        .byte(IS_CONNECTED)
        .byte(0)
        .byte(NO_AUDIO)
        .bytes(&stamp.to_le_bytes())
        .byte(REPORT_KIND)
        .byte(REPORT_LEN);
    put_pad(head, pad).until(LEN).into_bytes()
}

fn first_state(pad: &Pad, stamp: u32) -> Vec<u8> {
    const LEN: usize = 0x14;
    let mut plain = *pad;
    plain.set(Button::Guide, false);
    let head = Fields::default()
        .byte(IS_CONNECTED)
        .byte(0)
        .byte(NO_AUDIO)
        .bytes(&stamp.to_le_bytes())
        .until(8);
    put_pad(head, &plain).until(LEN).into_bytes()
}

fn capabilities(asked: u16) -> Result<Vec<u8>, NtStatus> {
    const DETAILED: u16 = 0x0102;
    const HAS_RUMBLE: u16 = 1;
    const EXACT_STICK: i16 = 0xffc0_u16 as i16;
    const EVERYTHING: Pad = Pad {
        buttons: 0xf7ff,
        triggers: [0xff; 2],
        left: [EXACT_STICK; 2],
        right: [EXACT_STICK; 2],
    };
    const BOTH_MOTORS: u16 = 0xffff;
    let head = Fields::default().short(ANSWERS);
    let (head, motors_at) = match asked {
        ANSWERS.. | DETAILED => {
            let head = head
                .byte(1)
                .byte(GAMEPAD)
                .short(HAS_RUMBLE)
                .short(VENDOR)
                .short(PRODUCT)
                .short(VERSION)
                .half(0);
            (head, 0x22)
        }
        FIRST..DETAILED => (head.byte(0).byte(GAMEPAD), 0x16),
        _ => return Err(NtStatus::INVALID_PARAMETER),
    };
    let all = put_pad(head, &EVERYTHING).until(motors_at);
    Ok(all.short(BOTH_MOTORS).into_bytes())
}

fn request_of(input: &[u8]) -> Result<u16, NtStatus> {
    let mut input = Input::new(input);
    let version = input.half()?;
    match input.byte()? {
        0 => Ok(version),
        _ => Err(NtStatus::INVALID_PARAMETER),
    }
}

impl Controller {
    pub(super) fn open(gamepad: Arc<Gamepad>) -> Arc<Self> {
        let opened = Arc::new(Self {
            gamepad: gamepad.clone(),
            waiting: Mutex::default(),
        });
        let follower: Weak<dyn Follower> = Arc::downgrade(&opened) as _;
        gamepad.follow(follower);
        opened
    }

    fn set_state(&self, input: &[u8]) -> Result<Progress, NtStatus> {
        const TURNS_MOTORS: u8 = 2;
        const STEP: u16 = 0x101;
        let &[0, _light, strong, weak, what, ..] = input else {
            return Err(NtStatus::INVALID_PARAMETER);
        };
        if what & TURNS_MOTORS != 0 {
            let [strong, weak] = [strong, weak].map(|speed| u16::from(speed) * STEP);
            self.gamepad.rumble(strong, weak)?;
        }
        Ok(Progress::done(Vec::new()))
    }

    fn wait(&self, request: &Arc<Request>, is_for_guide: bool) -> Result<Progress, NtStatus> {
        self.gamepad.state()?;
        let mut waiting = self.waiting.lock();
        waiting.retain(|waiting| waiting.request.is_pending());
        request.defer();
        waiting.push(Waiting {
            request: request.clone(),
            is_for_guide,
        });
        Ok(Progress::Pending)
    }
}

impl Follower for Controller {
    fn moved(&self, gamepad: &Gamepad, pad: &Pad) {
        let has_guide = pad.is_pressed(Button::Guide);
        let met: Vec<Waiting> = {
            let mut waiting = self.waiting.lock();
            waiting
                .extract_if(.., |waiting| has_guide || !waiting.is_for_guide)
                .collect()
        };
        if met.is_empty() {
            return;
        }
        let Ok((_, stamp)) = gamepad.state() else {
            return;
        };
        for waiting in met {
            waiting
                .request
                .finish(Ok(Progress::done(state(pad, stamp))));
        }
    }

    fn left(&self) {
        for waiting in std::mem::take(&mut *self.waiting.lock()) {
            waiting.request.finish(Err(NtStatus::DEVICE_NOT_CONNECTED));
        }
    }
}

impl Device for Controller {
    fn instance(&self) -> Option<String> {
        let [controller, _] = self.gamepad.ids();
        Some(controller)
    }

    fn control(&self, call: Control, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let bytes = match call.code {
            code::INFORMATION => Fields::default()
                .short(ANSWERS)
                .byte(1)
                .byte(0)
                .half(0)
                .short(VENDOR)
                .short(PRODUCT)
                .into_bytes(),
            code::STATE => {
                let (pad, stamp) = self.gamepad.state()?;
                match call.input.as_slice() {
                    [0] => first_state(&pad, stamp),
                    input => {
                        request_of(input)?;
                        state(&pad, stamp)
                    }
                }
            }
            code::CAPABILITIES => capabilities(request_of(&call.input)?)?,
            code::LIGHTS => {
                const FIRST_PLAYER: u8 = 6;
                request_of(&call.input)?;
                let lights = Fields::default().short(ANSWERS).byte(FIRST_PLAYER);
                lights.into_bytes()
            }
            code::BATTERY => {
                const HAS_CABLE: u8 = 1;
                const IS_FULL: u8 = 3;
                let battery = Fields::default().short(ANSWERS);
                battery.byte(HAS_CABLE).byte(IS_FULL).into_bytes()
            }
            code::AUDIO => Fields::default()
                .short(ANSWERS)
                .short(0)
                .short(0)
                .byte(NO_AUDIO)
                .into_bytes(),
            code::SET_STATE => return self.set_state(&call.input),
            code::POWER_OFF => Vec::new(),
            code::WAIT_FOR_GUIDE => return self.wait(request, true),
            code::WAIT_FOR_INPUT => return self.wait(request, false),
            _ => return Err(NtStatus::INVALID_DEVICE_REQUEST),
        };
        if call.capacity < bytes.len() {
            return Err(NtStatus::BUFFER_TOO_SMALL);
        }
        Ok(Progress::done(bytes))
    }
}
