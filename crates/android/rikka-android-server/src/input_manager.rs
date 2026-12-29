use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Reader, Result, Writer};
use rikka_android_interfaces::android::hardware::input::{
    IInputDevicesChangedListenerProxy, IInputManager,
};
use rikka_android_interfaces::android::os::PointerCaptureMode;
use rikka_android_keyboard::{Layout, key_code};
use rikka_types::CursorShape;

use crate::System;
use crate::gamepads::{Effect, Gamepad, MOTORS, STICKS, TRIGGERS};
use crate::input::{
    GAMEPAD, JOYSTICK, KEYBOARD, KEYBOARD_DEVICE, MOUSE, POINTER_DEVICE, TOUCH_DEVICE, TOUCHSCREEN,
};

const VIRTUAL_DEVICE: i32 = -1;
const PRESENT: i32 = 1;
const VIRTUAL_BUS: i32 = 6;
const NO_KEYS: i32 = 0;
const NO_LETTERS: i32 = 1;
const ALPHABETIC: i32 = 2;
const NOWHERE: i32 = -1;

const X: i32 = 0;
const Y: i32 = 1;
const PRESSURE: i32 = 2;
const SIZE: i32 = 3;
const VERTICAL_SCROLL: i32 = 9;
const HORIZONTAL_SCROLL: i32 = 10;

struct Machine {
    number: i32,
    name: &'static str,
    sources: i32,
    keyboard: i32,
}

const MACHINES: [Machine; 4] = [
    Machine {
        number: VIRTUAL_DEVICE,
        name: "Virtual",
        sources: KEYBOARD,
        keyboard: ALPHABETIC,
    },
    Machine {
        number: KEYBOARD_DEVICE,
        name: "Rikka keyboard",
        sources: KEYBOARD,
        keyboard: ALPHABETIC,
    },
    Machine {
        number: POINTER_DEVICE,
        name: "Rikka pointer",
        sources: MOUSE,
        keyboard: NO_KEYS,
    },
    Machine {
        number: TOUCH_DEVICE,
        name: "Rikka touchscreen",
        sources: TOUCHSCREEN,
        keyboard: NO_KEYS,
    },
];

pub(crate) struct InputManager(pub(crate) Arc<System>);

impl InputManager {
    fn characters(&self, device: i32, answer: &mut Writer) {
        answer.i32(device);
        answer.bool(true);
        self.0.keyboard.lock().characters.write(answer);
    }

    fn describe_gamepad(&self, gamepad: &Gamepad, answer: &mut Writer) {
        const USB: i32 = 3;
        let identity = &gamepad.identity;
        self.characters(gamepad.device, answer);
        answer.i32(gamepad.device);
        answer.i32(self.0.keyboard.lock().generation);
        answer.i32(gamepad.place);
        answer.optional_string(Some(&identity.name));
        answer.i32(identity.vendor.into());
        answer.i32(identity.product.into());
        answer.i32(USB);
        let descriptor = format!(
            "{:04x}-{:04x}-{}-{}",
            identity.vendor, identity.product, identity.serial, gamepad.place
        );
        answer.optional_string(Some(&descriptor));
        answer.bool(true);
        answer.bool(false);
        answer.i32(GAMEPAD | JOYSTICK);
        answer.i32(NO_LETTERS);
        (0..2).for_each(|_| answer.string8(None));
        answer.bool(true);
        (0..3).for_each(|_| answer.bool(false));
        (0..2).for_each(|_| answer.i32(0));
        answer.i32(NOWHERE);
        answer.bool(true);
        let sticks = STICKS.map(|axis| (axis, -1.0));
        let triggers = TRIGGERS.map(|axis| (axis, 0.0));
        let ranges: Vec<_> = sticks.into_iter().chain(triggers).collect();
        answer.list(ranges, |answer, (axis, least)| {
            const REST: f32 = 0.06;
            answer.i32(axis as i32);
            answer.i32(JOYSTICK);
            for value in [least, 1.0, REST, 0.0, 0.0] {
                answer.f32(value);
            }
        });
        answer.bool(false);
        answer.i32(NOWHERE);
    }

    fn describe(&self, machine: &Machine, answer: &mut Writer) {
        self.characters(machine.number, answer);
        answer.i32(machine.number);
        answer.i32(self.0.keyboard.lock().generation);
        answer.i32(0);
        answer.optional_string(Some(machine.name));
        (0..2).for_each(|_| answer.i32(0));
        answer.i32(VIRTUAL_BUS);
        answer.optional_string(Some(&format!("rikka-{}", machine.number)));
        answer.bool(false);
        answer.bool(machine.number == VIRTUAL_DEVICE);
        answer.i32(machine.sources);
        answer.i32(machine.keyboard);
        (0..2).for_each(|_| answer.string8(None));
        (0..4).for_each(|_| answer.bool(false));
        (0..2).for_each(|_| answer.i32(0));
        answer.i32(NOWHERE);
        answer.bool(true);
        let (width, height) = {
            let device = self.0.device.lock();
            (device.width as f32, device.height as f32)
        };
        let ranges = [(X, 0.0, width), (Y, 0.0, height), (PRESSURE, 0.0, 1.0)];
        let others = match machine.sources {
            MOUSE => vec![(VERTICAL_SCROLL, -1.0, 1.0), (HORIZONTAL_SCROLL, -1.0, 1.0)],
            _ => vec![(SIZE, 0.0, 1.0)],
        };
        let ranges: Vec<_> = match machine.sources {
            KEYBOARD => Vec::new(),
            _ => ranges.into_iter().chain(others).collect(),
        };
        answer.list(&ranges, |answer, (axis, least, most)| {
            answer.i32(*axis);
            answer.i32(machine.sources);
            answer.f32(*least);
            answer.f32(*most);
            (0..3).for_each(|_| answer.f32(0.0));
        });
        answer.bool(machine.sources == MOUSE);
        answer.i32(NOWHERE);
    }
}

fn cursor_shape(kind: i32) -> CursorShape {
    match kind {
        0 => CursorShape::Hidden,
        1001 => CursorShape::ContextMenu,
        1002 => CursorShape::Pointer,
        1003 => CursorShape::Help,
        1004 => CursorShape::Wait,
        1006 => CursorShape::Cell,
        1007 => CursorShape::Crosshair,
        1008 => CursorShape::Text,
        1009 => CursorShape::VerticalText,
        1010 => CursorShape::Alias,
        1011 => CursorShape::Copy,
        1012 => CursorShape::NoDrop,
        1013 => CursorShape::AllScroll,
        1014 => CursorShape::ResizeEastWest,
        1015 => CursorShape::ResizeNorthSouth,
        1016 => CursorShape::ResizeNorthEastSouthWest,
        1017 => CursorShape::ResizeNorthWestSouthEast,
        1018 => CursorShape::ZoomIn,
        1019 => CursorShape::ZoomOut,
        1020 => CursorShape::Grab,
        1021 => CursorShape::Grabbing,
        _ => CursorShape::Default,
    }
}

impl IInputManager for InputManager {
    fn get_input_device_ids(&self, _: Caller) -> Result<Vec<i32>> {
        let gamepads = self.0.gamepads.all().into_iter();
        let own = MACHINES.iter().map(|machine| machine.number);
        Ok(own.chain(gamepads.map(|gamepad| gamepad.device)).collect())
    }

    fn get_input_device(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        let number = data.i32()?;
        let found = MACHINES.iter().find(|machine| machine.number == number);
        tracing::trace!(number, "app reads device");
        let gamepads = self.0.gamepads.all();
        let gamepad = gamepads.iter().find(|gamepad| gamepad.device == number);
        if let Some(gamepad) = gamepad {
            answer.optional(Some(gamepad), |answer, gamepad| {
                self.describe_gamepad(gamepad, answer);
            });
            return Ok(());
        }
        answer.optional(found, |answer, machine| self.describe(machine, answer));
        Ok(())
    }

    fn get_key_character_map(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.i32(PRESENT);
        self.characters(VIRTUAL_DEVICE, answer);
        Ok(())
    }

    fn has_keys(
        &self,
        _: Caller,
        _: i32,
        _: i32,
        keys: Vec<i32>,
        _: usize,
    ) -> Result<(bool, Vec<bool>)> {
        let known: Vec<_> = {
            let keyboard = self.0.keyboard.lock();
            (0..u32::from(u8::MAX))
                .filter_map(|key| keyboard.code(key))
                .collect()
        };
        Ok((true, keys.iter().map(|key| known.contains(key)).collect()))
    }

    fn get_key_code_for_key_location(&self, _: Caller, _: i32, place: i32) -> Result<i32> {
        let key = (0..u32::from(u8::MAX)).find(|key| key_code(*key) == Some(place));
        Ok(key
            .and_then(|key| self.0.keyboard.lock().code(key))
            .unwrap_or(place))
    }

    fn register_input_devices_changed_listener(
        &self,
        caller: Caller,
        listener: Option<Binder>,
    ) -> Result<()> {
        if let Some(listener) = listener {
            self.0
                .state
                .lock()
                .device_listeners
                .insert(caller.process, listener);
        }
        Ok(())
    }

    fn request_pointer_capture(
        &self,
        _: Caller,
        channel: Option<Binder>,
        mode: PointerCaptureMode,
    ) -> Result<()> {
        if let Some(channel) = channel {
            let captures = mode != PointerCaptureMode::UNCAPTURED;
            self.0.capture_pointer(&channel, captures);
        }
        Ok(())
    }

    fn vibrate(&self, caller: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let device = data.i32()?;
        let effect = data.optional(|parcel| Effect::read(parcel, &MOTORS))?;
        let token = data.binder()?;
        self.0
            .gamepads
            .vibrate(caller.process, device, token, effect.unwrap_or_default());
        Ok(())
    }

    fn vibrate_combined(&self, caller: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let device = data.i32()?;
        let effect = data.optional(Effect::read_combined)?;
        let token = data.binder()?;
        self.0
            .gamepads
            .vibrate(caller.process, device, token, effect.unwrap_or_default());
        Ok(())
    }

    fn cancel_vibrate(&self, _: Caller, device: i32, token: Option<Binder>) -> Result<()> {
        self.0.gamepads.calm(device, token.as_ref());
        Ok(())
    }

    fn get_vibrator_ids(&self, _: Caller, device: i32) -> Result<Vec<i32>> {
        let gamepads = self.0.gamepads.all();
        let is_gamepad = gamepads.iter().any(|gamepad| gamepad.device == device);
        Ok(if is_gamepad {
            MOTORS.to_vec()
        } else {
            Vec::new()
        })
    }

    fn is_vibrating(&self, _: Caller, device: i32) -> Result<bool> {
        Ok(self.0.gamepads.is_vibrating(device))
    }

    fn set_pointer_icon(
        &self,
        caller: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let kind = data.optional(Reader::i32)?.unwrap_or_default();
        let state = self.0.state.lock();
        let gestured = state.gestures.pointed_window();
        let window = state
            .windows
            .iter()
            .find(|window| window.process == caller.process && Some(&window.client.0) == gestured);
        if let Some(window) = window {
            self.0.desktop.point(window.task, cursor_shape(kind));
        }
        answer.bool(window.is_some());
        Ok(())
    }
}

impl System {
    pub(crate) fn follow_layout(&self, keymap: &str) {
        match Layout::parse(keymap) {
            Ok(layout) => {
                let is_other = self.keyboard.lock().follow(layout);
                if is_other {
                    self.tell_devices_changed();
                }
            }
            Err(error) => tracing::error!(%error, "keyboard keeps its layout"),
        }
    }

    pub(crate) fn switch_layout(&self, group: u32) {
        let is_other = self.keyboard.lock().switch(group);
        if is_other {
            self.tell_devices_changed();
        }
    }

    pub(crate) fn devices_changed(&self) {
        self.keyboard.lock().generation += 1;
        self.tell_devices_changed();
    }

    fn tell_devices_changed(&self) {
        let generation = self.keyboard.lock().generation;
        let gamepads = self.gamepads.all().into_iter();
        let all = MACHINES.iter().map(|machine| machine.number);
        let changed: Vec<_> = all
            .chain(gamepads.map(|gamepad| gamepad.device))
            .flat_map(|number| [number, generation])
            .collect();
        let listeners: Vec<_> = self
            .state
            .lock()
            .device_listeners
            .values()
            .cloned()
            .collect();
        tracing::trace!(generation, "devices change");
        for listener in listeners {
            let told =
                IInputDevicesChangedListenerProxy(listener).on_input_devices_changed(&changed);
            if let Err(error) = told {
                tracing::debug!(%error, "app hears no more of devices");
            }
        }
    }
}
