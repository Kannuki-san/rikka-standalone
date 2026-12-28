use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;
use rustix::ioctl::{Getter, Opcode, Updater, ioctl, opcode};

use crate::gamepads::Identity;
use crate::pad::{Button, Pad};

const GROUP: u8 = b'E';
const TEXT_LEN: usize = 256;
const KEYS_LEN: usize = 96;
const AXES_LEN: usize = 8;

const GET_IDENTITY: Opcode = opcode::read::<[u16; 4]>(GROUP, 0x02);
const GET_NAME: Opcode = opcode::read::<[u8; TEXT_LEN]>(GROUP, 0x06);
const GET_SERIAL: Opcode = opcode::read::<[u8; TEXT_LEN]>(GROUP, 0x08);
const GET_HELD: Opcode = opcode::read::<[u8; KEYS_LEN]>(GROUP, 0x18);
const GET_KEYS: Opcode = opcode::read::<[u8; KEYS_LEN]>(GROUP, 0x21);
const GET_AXES: Opcode = opcode::read::<[u8; AXES_LEN]>(GROUP, 0x23);
const SET_EFFECT: Opcode = opcode::write::<Effect>(GROUP, 0x80);

mod kind {
    pub(super) const SYNC: u16 = 0;
    pub(super) const KEY: u16 = 1;
    pub(super) const AXIS: u16 = 3;
    pub(super) const EFFECT: u16 = 0x15;
}

mod key {
    pub(super) const SOUTH: u16 = 0x130;
    pub(super) const EAST: u16 = 0x131;
    pub(super) const NORTH: u16 = 0x133;
    pub(super) const WEST: u16 = 0x134;
    pub(super) const LEFT_SHOULDER: u16 = 0x136;
    pub(super) const RIGHT_SHOULDER: u16 = 0x137;
    pub(super) const LEFT_TRIGGER: u16 = 0x138;
    pub(super) const RIGHT_TRIGGER: u16 = 0x139;
    pub(super) const SELECT: u16 = 0x13a;
    pub(super) const START: u16 = 0x13b;
    pub(super) const MODE: u16 = 0x13c;
    pub(super) const LEFT_STICK: u16 = 0x13d;
    pub(super) const RIGHT_STICK: u16 = 0x13e;
    pub(super) const UP: u16 = 0x220;
    pub(super) const DOWN: u16 = 0x221;
    pub(super) const LEFT: u16 = 0x222;
    pub(super) const RIGHT: u16 = 0x223;
}

mod axis {
    pub(super) const X: u16 = 0x00;
    pub(super) const Y: u16 = 0x01;
    pub(super) const Z: u16 = 0x02;
    pub(super) const RX: u16 = 0x03;
    pub(super) const RY: u16 = 0x04;
    pub(super) const RZ: u16 = 0x05;
    pub(super) const GAS: u16 = 0x09;
    pub(super) const BRAKE: u16 = 0x0a;
    pub(super) const HAT_X: u16 = 0x10;
    pub(super) const HAT_Y: u16 = 0x11;
}

#[derive(Clone, Copy, Debug)]
struct Raw {
    kind: u16,
    code: u16,
    value: i32,
}

const RAW_LEN: usize = 24;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Effect {
    kind: u16,
    number: i16,
    direction: u16,
    trigger: [u16; 2],
    length: u16,
    delay: u16,
    padding: u16,
    strong: u16,
    weak: u16,
    rest: [u32; 7],
}

const _: () = assert!(size_of::<Effect>() == 48);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Stick { is_right: bool, is_vertical: bool },
    Trigger { is_right: bool },
    Cross { is_vertical: bool },
}

#[derive(Clone, Copy, Debug)]
struct Axis {
    code: u16,
    target: Target,
    least: i32,
    most: i32,
}

#[derive(Debug)]
pub(crate) struct Device {
    file: File,
    pub(crate) identity: Identity,
    axes: Vec<Axis>,
    has_letters: bool,
    has_trigger_axes: bool,
    pub(crate) pad: Pad,
    effect: Option<i16>,
    is_behind: bool,
}

fn has(bits: &[u8], number: u16) -> bool {
    let byte = bits.get(usize::from(number / 8));
    byte.is_some_and(|byte| byte & 1 << (number % 8) != 0)
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|byte| *byte == 0);
    String::from_utf8_lossy(&bytes[..end.unwrap_or(bytes.len())]).into_owned()
}

fn driver_of(node: &Path) -> Option<String> {
    let name = node.file_name()?.to_str()?;
    let link = Path::new("/sys/class/input").join(name);
    let driver = std::fs::read_link(link.join("device/device/driver")).ok()?;
    Some(driver.file_name()?.to_str()?.to_owned())
}

fn ends(file: &File, code: u16) -> Option<[i32; 3]> {
    macro_rules! of {
        ($($code:ident),*) => {
            match code {
                $(axis::$code => {
                    const GET: Opcode =
                        opcode::read::<[i32; 6]>(GROUP, 0x40 + axis::$code as u8);
                    unsafe { ioctl(file, Getter::<GET, [i32; 6]>::new()) }.ok()
                })*
                _ => None,
            }
        };
    }
    let [value, least, most, ..] = of!(X, Y, Z, RX, RY, RZ, GAS, BRAKE, HAT_X, HAT_Y)?;
    Some([value, least, most])
}

fn targets(axes: &[u8; AXES_LEN]) -> Vec<(u16, Target)> {
    let stick = |is_right, is_vertical| Target::Stick {
        is_right,
        is_vertical,
    };
    let trigger = |is_right| Target::Trigger { is_right };
    let mut found = vec![
        (axis::X, stick(false, false)),
        (axis::Y, stick(false, true)),
        (axis::HAT_X, Target::Cross { is_vertical: false }),
        (axis::HAT_Y, Target::Cross { is_vertical: true }),
        (axis::BRAKE, trigger(false)),
        (axis::GAS, trigger(true)),
    ];
    if has(axes, axis::RX) && has(axes, axis::RY) {
        found.extend([
            (axis::RX, stick(true, false)),
            (axis::RY, stick(true, true)),
            (axis::Z, trigger(false)),
            (axis::RZ, trigger(true)),
        ]);
    } else {
        found.extend([(axis::Z, stick(true, false)), (axis::RZ, stick(true, true))]);
    }
    found.retain(|(code, _)| has(axes, *code));
    found
}

impl Axis {
    fn move_to(&self, value: i32, pad: &mut Pad) {
        let (least, most) = (i64::from(self.least), i64::from(self.most));
        let part = |steps: i64| {
            let width = (most - least).max(1);
            (i64::from(value).clamp(least, most) - least) * steps / width
        };
        match self.target {
            Target::Stick {
                is_right,
                is_vertical,
            } => {
                let across = part(i64::from(u16::MAX)) as u16;
                let across = if is_vertical { !across } else { across };
                let side = across.wrapping_sub(0x8000) as i16;
                let stick = if is_right {
                    &mut pad.right
                } else {
                    &mut pad.left
                };
                stick[usize::from(is_vertical)] = side;
            }
            Target::Trigger { is_right } => {
                pad.triggers[usize::from(is_right)] = part(i64::from(u8::MAX)) as u8;
            }
            Target::Cross { is_vertical } => {
                let (less, more) = if is_vertical {
                    (Button::Up, Button::Down)
                } else {
                    (Button::Left, Button::Right)
                };
                pad.set(less, value < 0);
                pad.set(more, value > 0);
            }
        }
    }
}

impl Device {
    pub(crate) fn open(node: &Path) -> io::Result<Option<Self>> {
        let open = |writes: bool| {
            OpenOptions::new()
                .read(true)
                .write(writes)
                .custom_flags(OFlags::NONBLOCK.bits() as i32)
                .open(node)
        };
        let file = open(true).or_else(|_| open(false))?;
        let keys = unsafe { ioctl(&file, Getter::<GET_KEYS, [u8; KEYS_LEN]>::new())? };
        if !has(&keys, key::SOUTH) {
            return Ok(None);
        }
        let [_, vendor, product, version] =
            unsafe { ioctl(&file, Getter::<GET_IDENTITY, [u16; 4]>::new())? };
        let name = unsafe { ioctl(&file, Getter::<GET_NAME, [u8; TEXT_LEN]>::new())? };
        let serial = unsafe { ioctl(&file, Getter::<GET_SERIAL, [u8; TEXT_LEN]>::new()) };
        let axes = unsafe { ioctl(&file, Getter::<GET_AXES, [u8; AXES_LEN]>::new())? };
        let axes: Vec<_> = targets(&axes)
            .into_iter()
            .filter_map(|(code, target)| {
                let [_, least, most] = ends(&file, code)?;
                Some(Axis {
                    code,
                    target,
                    least,
                    most,
                })
            })
            .collect();
        let driver = driver_of(node).unwrap_or_default();
        let mut device = Self {
            identity: Identity {
                name: text(&name),
                serial: serial.map(|serial| text(&serial)).unwrap_or_default(),
                vendor,
                product,
                version,
                node: PathBuf::from(node),
            },
            has_letters: driver.starts_with("xpad") || driver == "xone-gip-gamepad",
            has_trigger_axes: axes
                .iter()
                .any(|axis| matches!(axis.target, Target::Trigger { .. })),
            axes,
            file,
            pad: Pad::default(),
            effect: None,
            is_behind: false,
        };
        device.catch_up()?;
        Ok(Some(device))
    }

    pub(crate) fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    fn press(&mut self, code: u16, is_pressed: bool) {
        let (north, west) = if self.has_letters {
            (Button::X, Button::Y)
        } else {
            (Button::Y, Button::X)
        };
        let button = match code {
            key::SOUTH => Button::A,
            key::EAST => Button::B,
            key::NORTH => north,
            key::WEST => west,
            key::LEFT_SHOULDER => Button::LeftShoulder,
            key::RIGHT_SHOULDER => Button::RightShoulder,
            key::SELECT => Button::Back,
            key::START => Button::Start,
            key::MODE => Button::Guide,
            key::LEFT_STICK => Button::LeftStick,
            key::RIGHT_STICK => Button::RightStick,
            key::UP => Button::Up,
            key::DOWN => Button::Down,
            key::LEFT => Button::Left,
            key::RIGHT => Button::Right,
            key::LEFT_TRIGGER | key::RIGHT_TRIGGER => {
                if !self.has_trigger_axes {
                    let side = usize::from(code == key::RIGHT_TRIGGER);
                    self.pad.triggers[side] = if is_pressed { u8::MAX } else { 0 };
                }
                return;
            }
            _ => return,
        };
        self.pad.set(button, is_pressed);
    }

    fn catch_up(&mut self) -> io::Result<()> {
        let held = unsafe { ioctl(&self.file, Getter::<GET_HELD, [u8; KEYS_LEN]>::new())? };
        self.pad = Pad::default();
        for code in (key::SOUTH..=key::RIGHT_STICK).chain(key::UP..=key::RIGHT) {
            if has(&held, code) {
                self.press(code, true);
            }
        }
        for axis in &self.axes {
            if let Some([value, ..]) = ends(&self.file, axis.code) {
                axis.move_to(value, &mut self.pad);
            }
        }
        Ok(())
    }

    pub(crate) fn read(&mut self) -> io::Result<bool> {
        const LOST: u16 = 3;
        let before = self.pad;
        let mut bytes = [0; RAW_LEN * 64];
        loop {
            let len = match self.file.read(&mut bytes) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(len) => len,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            };
            for raw in bytes[..len].as_chunks::<RAW_LEN>().0 {
                let half = |at: usize| u16::from_le_bytes([raw[at], raw[at + 1]]);
                let raw = Raw {
                    kind: half(16),
                    code: half(18),
                    value: i32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]),
                };
                match raw.kind {
                    kind::SYNC if raw.code == LOST => self.is_behind = true,
                    kind::SYNC if self.is_behind => {
                        self.is_behind = false;
                        self.catch_up()?;
                    }
                    kind::KEY if !self.is_behind => self.press(raw.code, raw.value != 0),
                    kind::AXIS if !self.is_behind => {
                        let axis = self.axes.iter().find(|axis| axis.code == raw.code);
                        if let Some(axis) = axis {
                            axis.move_to(raw.value, &mut self.pad);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(self.pad != before)
    }

    pub(crate) fn rumble(&mut self, strong: u16, weak: u16) -> io::Result<()> {
        const RUMBLES: u16 = 0x50;
        const NEW: i16 = -1;
        const LASTING: u16 = u16::MAX;
        let mut effect = Effect {
            kind: RUMBLES,
            number: self.effect.unwrap_or(NEW),
            direction: 0,
            trigger: [0; 2],
            length: LASTING,
            delay: 0,
            padding: 0,
            strong,
            weak,
            rest: [0; 7],
        };
        unsafe { ioctl(&self.file, Updater::<SET_EFFECT, Effect>::new(&mut effect))? };
        self.effect = Some(effect.number);
        let is_on = strong != 0 || weak != 0;
        let mut event = [0; RAW_LEN];
        event[16..18].copy_from_slice(&kind::EFFECT.to_le_bytes());
        event[18..20].copy_from_slice(&(effect.number as u16).to_le_bytes());
        event[20..24].copy_from_slice(&i32::from(is_on).to_le_bytes());
        self.file.write_all(&event)
    }
}
