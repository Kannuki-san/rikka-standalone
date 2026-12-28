use std::collections::HashMap;

use rikka_nt_abi::Plain;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Accelerator {
    pub(crate) flags: u8,
    pub(crate) padding: u8,
    pub(crate) key: u16,
    pub(crate) command: u16,
}

unsafe impl Plain for Accelerator {}

const IS_VIRTUAL_KEY: u8 = 0x01;
const NEEDS_SHIFT: u8 = 0x04;
const NEEDS_CONTROL: u8 = 0x08;
const NEEDS_ALT: u8 = 0x10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers {
    pub(crate) has_shift: bool,
    pub(crate) has_control: bool,
    pub(crate) has_alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stroke {
    Key(u16),
    Letter(u16),
}

impl Accelerator {
    pub(crate) fn matches(&self, stroke: Stroke, held: Modifiers) -> bool {
        match stroke {
            Stroke::Key(key) => {
                let wants = |flag: u8| self.flags & flag != 0;
                self.flags & IS_VIRTUAL_KEY != 0
                    && self.key == key
                    && wants(NEEDS_SHIFT) == held.has_shift
                    && wants(NEEDS_CONTROL) == held.has_control
                    && wants(NEEDS_ALT) == held.has_alt
            }
            Stroke::Letter(letter) => {
                self.flags & IS_VIRTUAL_KEY == 0
                    && self.key == letter
                    && (self.flags & NEEDS_ALT != 0) == held.has_alt
            }
        }
    }
}

pub(crate) type Tables = HashMap<u32, Vec<Accelerator>>;
