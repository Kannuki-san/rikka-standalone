use std::sync::atomic::{AtomicU32, Ordering};

use rikka_android_binder::Binder;
use rikka_android_desktop::{Input, Scroll};
use rikka_android_keyboard::Modifiers;

use crate::System;
use crate::keyboard::Stroke;
use crate::system::State;
use crate::vsync::now;
use crate::windows::Window;

const KEY: u32 = 0;
const MOTION: u32 = 1;
const FOCUS: u32 = 3;
const CAPTURE: u32 = 4;
const HEADER_LEN: usize = 8;
const KEY_LEN: usize = 96;
const MOTION_LEN: usize = 160;
const POINTER_LEN: usize = 144;
const FOCUS_LEN: usize = 8;

pub(crate) const KEYBOARD: i32 = 0x101;
pub(crate) const MOUSE: i32 = 0x2002;
pub(crate) const TOUCHSCREEN: i32 = 0x1002;
pub(crate) const KEYBOARD_DEVICE: i32 = 1;
pub(crate) const POINTER_DEVICE: i32 = 2;
pub(crate) const TOUCH_DEVICE: i32 = 3;
const CAPTURED_MOUSE: i32 = 0x2_0004;
pub(crate) const GAMEPAD: i32 = 0x501;
pub(crate) const JOYSTICK: i32 = 0x100_0010;
const NO_TOOL: i32 = 0;
const FINGER: i32 = 1;
const MOUSE_TOOL: i32 = 3;

const DOWN: i32 = 0;
const UP: i32 = 1;
const MOVE: i32 = 2;
const CANCEL: i32 = 3;
const OUTSIDE: i32 = 4;
const POINTER_DOWN: i32 = 5;
const POINTER_UP: i32 = 6;
const HOVER_MOVE: i32 = 7;
const SCROLL: i32 = 8;
const HOVER_ENTER: i32 = 9;
const HOVER_EXIT: i32 = 10;
const BUTTON_PRESS: i32 = 11;
const BUTTON_RELEASE: i32 = 12;
const INDEX_SHIFT: usize = 8;
const PRIMARY: i32 = 1;
const SIDE_BUTTONS: [(i32, i32); 2] = [(1 << 3, 4), (1 << 4, 125)];

const X: u32 = 0;
const Y: u32 = 1;
const PRESSURE: u32 = 2;
const SIZE: u32 = 3;
const VERTICAL_SCROLL: u32 = 9;
const HORIZONTAL_SCROLL: u32 = 10;
const RELATIVE_X: u32 = 27;
const RELATIVE_Y: u32 = 28;

const NOT_FOCUSABLE: i32 = 1 << 3;
const NOT_TOUCHABLE: i32 = 1 << 4;
const NOT_TOUCH_MODAL: i32 = 1 << 5;
const WATCHES_OUTSIDE: i32 = 1 << 18;

static SEQUENCE: AtomicU32 = AtomicU32::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Finger {
    Real(i32),
    Pointer,
}

#[derive(Clone, Copy, Debug)]
struct Contact {
    finger: Finger,
    identity: i32,
    x: f64,
    y: f64,
}

impl Contact {
    const fn of_pointer((x, y): (f64, f64)) -> Self {
        Self {
            finger: Finger::Pointer,
            identity: 0,
            x,
            y,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Gestures {
    buttons: i32,
    pointer: Option<(f64, f64)>,
    modifiers: i32,
    target: Option<Binder>,
    hovered: Option<Binder>,
    down_time: i64,
    fingers: Vec<Contact>,
    moved: bool,
    key_down_time: i64,
    held_key: Option<(u32, i32)>,
    captor: Option<(Binder, i32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Mouse,
    Touch,
    Captured,
}

pub(crate) struct Stick<'a> {
    pub(crate) device: i32,
    pub(crate) axes: &'a [(u32, f32)],
}

struct Motion<'a> {
    action: i32,
    button: i32,
    buttons: i32,
    modifiers: i32,
    down_time: i64,
    origin: Origin,
    contacts: &'a [Contact],
    scroll: Scroll,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Press {
    device: i32,
    source: i32,
    pub(crate) code: i32,
    scan: u32,
    pub(crate) is_pressed: bool,
    repeat: i32,
    pub(crate) modifiers: i32,
    down_time: i64,
    is_replacement: bool,
}

impl Press {
    pub(crate) fn replaced_by(self, code: i32) -> Self {
        Self {
            code,
            modifiers: 0,
            is_replacement: true,
            ..self
        }
    }

    pub(crate) fn message(&self) -> Vec<u8> {
        const REPLACES_OTHER: i32 = 0x400;
        let mut message = Message::new(KEY, KEY_LEN);
        message.i64(8, now());
        message.i32(16, self.device);
        message.i32(20, self.source);
        message.i32(60, if self.is_pressed { DOWN } else { UP });
        if self.is_replacement {
            message.i32(64, REPLACES_OTHER);
        }
        message.i32(68, self.code);
        message.i32(72, self.scan as i32);
        message.i32(76, self.modifiers);
        message.i32(80, self.repeat);
        message.i64(88, self.down_time);
        message.0
    }
}

struct Message(Vec<u8>);

impl Message {
    fn new(kind: u32, len: usize) -> Self {
        let mut message = Self(vec![0; HEADER_LEN + len]);
        message.0[..4].copy_from_slice(&kind.to_le_bytes());
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        message.0[4..8].copy_from_slice(&sequence.to_le_bytes());
        message.i32(0, sequence as i32);
        message
    }

    fn bytes(&mut self, at: usize, bytes: &[u8]) {
        let at = HEADER_LEN + at;
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn i32(&mut self, at: usize, value: i32) {
        self.bytes(at, &value.to_le_bytes());
    }

    fn i64(&mut self, at: usize, value: i64) {
        self.bytes(at, &value.to_le_bytes());
    }

    fn f32(&mut self, at: usize, value: f32) {
        self.bytes(at, &value.to_le_bytes());
    }

    fn axes(&mut self, pointer: usize, axes: &[(u32, f32)]) {
        let set = axes
            .iter()
            .filter(|(axis, value)| *axis <= Y || *value != 0.0);
        let mut bits = 0_u64;
        for (place, (axis, value)) in set.enumerate() {
            bits |= 1 << 63 >> axis;
            self.f32(pointer + 16 + place * 4, *value);
        }
        self.bytes(pointer + 8, &bits.to_le_bytes());
    }
}

impl Window {
    fn send(&self, message: Message) {
        if let Some(input) = &self.input {
            input.give(message.0);
        }
    }

    pub(crate) fn tell_focus(&self, has_focus: bool) {
        let mut message = Message::new(FOCUS, FOCUS_LEN);
        message.bytes(4, &[has_focus.into()]);
        self.send(message);
    }

    pub(crate) fn tell_capture(&self, has_pointer: bool) {
        let mut message = Message::new(CAPTURE, FOCUS_LEN);
        message.bytes(4, &[has_pointer.into()]);
        self.send(message);
    }

    fn motion_message(&self, device: i32, source: i32, count: usize) -> Message {
        let mut message = Message::new(MOTION, MOTION_LEN + POINTER_LEN * count);
        message.i32(4, count as i32);
        message.i64(8, now());
        message.i32(16, device);
        message.i32(20, source);
        for unit in [96, 108, 120, 124, 136, 148] {
            message.f32(unit, 1.0);
        }
        for cursor in [128, 132] {
            message.f32(cursor, f32::NAN);
        }
        message
    }

    fn tell_sticks(&self, stick: &Stick<'_>) {
        let mut message = self.motion_message(stick.device, JOYSTICK, 1);
        message.i32(60, MOVE);
        message.i32(MOTION_LEN + 4, NO_TOOL);
        message.axes(MOTION_LEN, stick.axes);
        self.send(message);
    }

    fn tell_motion(&self, motion: &Motion<'_>) {
        let (action, buttons) = (motion.action, motion.buttons);
        tracing::trace!(origin = ?motion.origin, action, buttons, contacts = ?motion.contacts, "motion");
        let count = motion.contacts.len();
        let (device, source, tool) = match motion.origin {
            Origin::Touch => (TOUCH_DEVICE, TOUCHSCREEN, FINGER),
            Origin::Mouse => (POINTER_DEVICE, MOUSE, MOUSE_TOOL),
            Origin::Captured => (POINTER_DEVICE, CAPTURED_MOUSE, MOUSE_TOOL),
        };
        let mut message = self.motion_message(device, source, count);
        message.i32(60, motion.action);
        message.i32(64, motion.button);
        message.i32(72, motion.modifiers);
        message.i32(76, motion.buttons);
        message.i64(88, motion.down_time);
        if motion.origin != Origin::Captured {
            message.f32(112, -self.frame.left as f32);
            message.f32(116, -self.frame.top as f32);
        }
        if let (Origin::Mouse, [cursor]) = (motion.origin, motion.contacts) {
            message.f32(128, cursor.x as f32);
            message.f32(132, cursor.y as f32);
        }
        for (index, contact) in motion.contacts.iter().enumerate() {
            let at = MOTION_LEN + index * POINTER_LEN;
            message.i32(at, contact.identity);
            message.i32(at + 4, tool);
            let is_pressed = motion.origin == Origin::Touch || motion.buttons != 0;
            let pushed = match motion.origin {
                Origin::Captured => (contact.x as f32, contact.y as f32),
                _ => (0.0, 0.0),
            };
            let axes = [
                (X, contact.x as f32),
                (Y, contact.y as f32),
                (PRESSURE, if is_pressed { 1.0 } else { 0.0 }),
                (SIZE, 1.0),
                (VERTICAL_SCROLL, -motion.scroll.vertical as f32),
                (HORIZONTAL_SCROLL, motion.scroll.horizontal as f32),
                (RELATIVE_X, pushed.0),
                (RELATIVE_Y, pushed.1),
            ];
            message.axes(at, &axes);
        }
        self.send(message);
    }

    fn tell_key(&self, press: Press) {
        if let Some(input) = &self.input {
            let message = press.message();
            let sequence = [message[4], message[5], message[6], message[7]];
            input.expect_answer(u32::from_le_bytes(sequence), press);
            input.give(message);
        }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let frame = &self.frame;
        (f64::from(frame.left)..f64::from(frame.right)).contains(&x)
            && (f64::from(frame.top)..f64::from(frame.bottom)).contains(&y)
    }
}

fn android_modifiers(held: u32, locked: u32) -> i32 {
    const PAIRS: [(u32, i32); 5] = [
        (1, 0x41),
        (1 << 2, 0x3000),
        (1 << 3, 0x12),
        (1 << 6, 0x3_0000),
        (1 << 7, 0x22),
    ];
    const CAPS_LOCK: i32 = 0x10_0000;
    const NUM_LOCK: i32 = 0x20_0000;
    let mut modifiers = PAIRS
        .iter()
        .filter(|(bit, _)| held & bit != 0)
        .fold(0, |all, (_, modifier)| all | modifier);
    if locked & 1 << 1 != 0 {
        modifiers |= CAPS_LOCK;
    }
    if locked & 1 << 4 != 0 {
        modifiers |= NUM_LOCK;
    }
    modifiers
}

fn button_bit(button: u32) -> i32 {
    match button {
        0x110 => 1,
        0x111 => 1 << 1,
        0x112 => 1 << 2,
        0x113 | 0x116 => 1 << 3,
        0x114 | 0x115 => 1 << 4,
        _ => 0,
    }
}

impl State {
    pub(crate) fn window(&self, client: &Binder) -> Option<&Window> {
        self.windows
            .iter()
            .find(|window| window.client.0 == *client)
    }

    fn window_at(&self, task: i32, x: f64, y: f64) -> Option<&Window> {
        let of_task = self.windows.iter().rev().filter(|window| {
            window.task == task
                && window.is_visible
                && window.input.is_some()
                && window.attributes.flags & NOT_TOUCHABLE == 0
        });
        of_task.into_iter().find(|window| {
            let is_modal = window.attributes.flags & (NOT_TOUCH_MODAL | NOT_FOCUSABLE) == 0;
            window.contains(x, y) || is_modal
        })
    }

    pub(crate) fn focusable_window(&self, task: i32) -> Option<&Window> {
        self.windows.iter().rev().find(|window| {
            window.task == task && window.is_visible && window.attributes.flags & NOT_FOCUSABLE == 0
        })
    }

    fn settle_focus(&mut self) {
        let wanted = self
            .focused_task
            .and_then(|task| self.focusable_window(task));
        let wanted = wanted.map(|window| window.client.0.clone());
        if wanted == self.focused_window {
            return;
        }
        let before = std::mem::replace(&mut self.focused_window, wanted);
        if let Some(window) = before.and_then(|before| self.window(&before)) {
            window.tell_focus(false);
        }
        if let Some(window) = self
            .focused_window
            .as_ref()
            .and_then(|client| self.window(client))
        {
            window.tell_focus(true);
        }
    }
}

impl System {
    pub(crate) fn hear_input(&self, task: i32, input: Input) {
        if let Input::Modifiers { layout, .. } = input {
            self.switch_layout(layout);
        }
        if let Input::Key {
            key,
            is_pressed: true,
            ..
        } = input
            && let Some(Stroke::Character(character)) = self.keyboard.lock().stroke(key)
        {
            return self.write_text(task, character.encode_utf8(&mut [0; 4]));
        }
        let mut state = self.state.lock();
        let state = &mut *state;
        let mut gestures = std::mem::take(&mut state.gestures);
        match input {
            Input::PointerPushed { x, y } => gestures.push(state, x, y),
            Input::PointerMoved { .. } | Input::PointerLeft { .. } if gestures.captor.is_some() => {
            }
            Input::Button {
                button, is_pressed, ..
            } if gestures.captor.is_some() => {
                gestures.press_captured(state, button_bit(button), is_pressed);
            }
            Input::Scrolled { scroll, .. } if gestures.captor.is_some() => {
                gestures.tell_captor(state, SCROLL, 0, (0.0, 0.0), scroll);
            }
            Input::PointerMoved { x, y, .. } => {
                gestures.pointer = Some((x, y));
                gestures.point(state, task, x, y);
            }
            Input::PointerLeft { .. } => {
                if let Some(window) = gestures
                    .hovered
                    .take()
                    .and_then(|client| state.window(&client))
                {
                    gestures.tell_pointer(window, HOVER_EXIT, 0);
                }
                gestures.let_go(state);
                gestures.pointer = None;
            }
            Input::Button {
                button, is_pressed, ..
            } => {
                let bit = button_bit(button);
                let key = SIDE_BUTTONS.iter().find(|(side, _)| *side == bit);
                if let (Some((_, code)), Some(window)) = (key, state.focused()) {
                    window.tell_key(Press {
                        device: POINTER_DEVICE,
                        source: MOUSE,
                        code: *code,
                        scan: 0,
                        is_pressed,
                        repeat: 0,
                        modifiers: 0,
                        down_time: now(),
                        is_replacement: false,
                    });
                }
                match bit {
                    PRIMARY if is_tapped(state, task) => gestures.tap(state, task, is_pressed),
                    _ => gestures.press(state, task, bit, is_pressed),
                }
            }
            Input::Scrolled { scroll, .. } => {
                if let Some((x, y)) = gestures.pointer
                    && let Some(window) = state.window_at(task, x, y)
                {
                    let contacts = [gestures.contact()];
                    window.tell_motion(&Motion {
                        action: SCROLL,
                        scroll,
                        contacts: &contacts,
                        ..gestures.pointer_motion(SCROLL, 0)
                    });
                }
            }
            Input::Key {
                key, is_pressed, ..
            } => {
                if let Some(Stroke::Key(code, Modifiers(modifiers))) =
                    self.keyboard.lock().stroke(key)
                {
                    gestures.key(state, key, code, modifiers, is_pressed);
                }
            }
            Input::Modifiers { held, locked, .. } => {
                gestures.modifiers = android_modifiers(held, locked);
            }
            Input::TouchDown { finger, x, y, .. } => {
                gestures.touch(state, task, Finger::Real(finger), x, y)
            }
            Input::TouchMoved { finger, x, y, .. } => {
                gestures.moved |= gestures.slide(Finger::Real(finger), x, y);
            }
            Input::TouchUp { finger, .. } => gestures.lift(state, Finger::Real(finger)),
            Input::TouchFrame => {
                if std::mem::take(&mut gestures.moved) {
                    gestures.tell_touch(state, MOVE);
                }
            }
            Input::TouchCanceled => {
                gestures.cancel_touch(state);
            }
        }
        state.gestures = gestures;
    }
}

fn is_tapped(state: &State, task: i32) -> bool {
    state.tasks.task(task).is_some_and(|task| task.is_tapped)
}

const NO_CONTACT: &[Contact] = &[];

impl Gestures {
    pub(crate) fn pointed_window(&self) -> Option<&Binder> {
        self.target.as_ref().or(self.hovered.as_ref())
    }

    fn contact(&self) -> Contact {
        Contact::of_pointer(self.pointer.unwrap_or_default())
    }

    fn cancel_touch(&mut self, state: &State) {
        if !self.fingers.is_empty() {
            self.tell_touch(state, CANCEL);
            self.fingers.clear();
            self.target = None;
        }
    }

    fn let_go(&mut self, state: &State) {
        let is_tapping = |contact: &Contact| contact.finger == Finger::Pointer;
        if self.fingers.iter().any(is_tapping) {
            self.cancel_touch(state);
        }
        if std::mem::take(&mut self.buttons) != 0
            && let Some(target) = self.target.take()
            && let Some(window) = state.window(&target)
        {
            self.tell_pointer(window, CANCEL, 0);
        }
    }

    fn pointer_motion(&self, action: i32, button: i32) -> Motion<'static> {
        Motion {
            action,
            button,
            buttons: self.buttons,
            modifiers: self.modifiers,
            down_time: self.down_time,
            origin: Origin::Mouse,
            contacts: NO_CONTACT,
            scroll: Scroll::default(),
        }
    }

    fn tell_pointer(&self, window: &Window, action: i32, button: i32) {
        let contacts = [self.contact()];
        window.tell_motion(&Motion {
            contacts: &contacts,
            ..self.pointer_motion(action, button)
        });
    }

    fn tell_captor(&self, state: &State, action: i32, button: i32, by: (f64, f64), scroll: Scroll) {
        let captor = self.captor.as_ref();
        if let Some(window) = captor.and_then(|(captor, _)| state.window(captor)) {
            window.tell_motion(&Motion {
                origin: Origin::Captured,
                contacts: &[Contact::of_pointer(by)],
                scroll,
                ..self.pointer_motion(action, button)
            });
        }
    }

    fn push(&self, state: &State, x: f64, y: f64) {
        self.tell_captor(state, MOVE, 0, (x, y), Scroll::default());
    }

    fn press_captured(&mut self, state: &State, bit: i32, is_pressed: bool) {
        let still = (0.0, 0.0);
        let tell = |gestures: &Self, action, button| {
            gestures.tell_captor(state, action, button, still, Scroll::default());
        };
        if is_pressed {
            let is_first = self.buttons == 0;
            if is_first {
                self.down_time = now();
            }
            self.buttons |= bit;
            tell(self, if is_first { DOWN } else { MOVE }, 0);
            tell(self, BUTTON_PRESS, bit);
        } else {
            self.buttons &= !bit;
            tell(self, BUTTON_RELEASE, bit);
            tell(self, if self.buttons == 0 { UP } else { MOVE }, 0);
        }
    }

    fn point(&mut self, state: &State, task: i32, x: f64, y: f64) {
        if self.slide(Finger::Pointer, x, y) {
            self.tell_touch(state, MOVE);
            return;
        }
        if self.buttons != 0
            && let Some(target) = &self.target
        {
            if let Some(window) = state.window(target) {
                self.tell_pointer(window, MOVE, 0);
            }
            return;
        }
        if is_tapped(state, task) {
            return;
        }
        let under = state.window_at(task, x, y);
        let client = under.map(|window| window.client.0.clone());
        if client != self.hovered {
            let before = std::mem::replace(&mut self.hovered, client);
            if let Some(window) = before.and_then(|before| state.window(&before)) {
                self.tell_pointer(window, HOVER_EXIT, 0);
            }
            if let Some(window) = under {
                self.tell_pointer(window, HOVER_ENTER, 0);
            }
        }
        if let Some(window) = under {
            self.tell_pointer(window, HOVER_MOVE, 0);
        }
    }

    fn tap(&mut self, state: &State, task: i32, is_pressed: bool) {
        let Some((x, y)) = self.pointer.filter(|_| self.buttons == 0) else {
            return;
        };
        match is_pressed {
            true => self.touch(state, task, Finger::Pointer, x, y),
            false => self.lift(state, Finger::Pointer),
        }
    }

    fn press(&mut self, state: &State, task: i32, bit: i32, is_pressed: bool) {
        let is_expected = match is_pressed {
            true => self.fingers.is_empty(),
            false => self.buttons & bit != 0,
        };
        if !is_expected {
            return;
        }
        let Some((x, y)) = self.pointer else {
            return;
        };
        if is_pressed {
            let is_first = self.buttons == 0;
            if is_first {
                let under = state.window_at(task, x, y);
                self.target = under.map(|window| window.client.0.clone());
                self.down_time = now();
                self.tell_outside(state, task);
                if let (Some(window), Some(_)) = (under, self.hovered.take()) {
                    self.tell_pointer(window, HOVER_EXIT, 0);
                }
            }
            self.buttons |= bit;
            if let Some(window) = self.target.as_ref().and_then(|target| state.window(target)) {
                self.tell_pointer(window, if is_first { DOWN } else { MOVE }, 0);
                self.tell_pointer(window, BUTTON_PRESS, bit);
            }
            return;
        }
        self.buttons &= !bit;
        let is_last = self.buttons == 0;
        if let Some(window) = self.target.as_ref().and_then(|target| state.window(target)) {
            self.tell_pointer(window, BUTTON_RELEASE, bit);
            self.tell_pointer(window, if is_last { UP } else { MOVE }, 0);
        }
        if is_last {
            self.target = None;
            self.point(state, task, x, y);
        }
    }

    fn tell_outside(&self, state: &State, task: i32) {
        let others = state.windows.iter().filter(|window| {
            window.task == task
                && window.is_visible
                && window.attributes.flags & WATCHES_OUTSIDE != 0
                && Some(&window.client.0) != self.target.as_ref()
        });
        for window in others {
            self.tell_pointer(window, OUTSIDE, 0);
        }
    }

    fn tell_touch(&self, state: &State, action: i32) {
        let Some(window) = self.target.as_ref().and_then(|target| state.window(target)) else {
            return;
        };
        if self.fingers.is_empty() {
            return;
        }
        window.tell_motion(&Motion {
            origin: Origin::Touch,
            contacts: &self.fingers,
            ..self.pointer_motion(action, 0)
        });
    }

    fn slide(&mut self, finger: Finger, x: f64, y: f64) -> bool {
        let mut fingers = self.fingers.iter_mut();
        let Some(contact) = fingers.find(|contact| contact.finger == finger) else {
            return false;
        };
        (contact.x, contact.y) = (x, y);
        true
    }

    fn touch(&mut self, state: &State, task: i32, finger: Finger, x: f64, y: f64) {
        if self.buttons != 0 {
            self.let_go(state);
        }
        let is_free = |identity: &i32| {
            let mut fingers = self.fingers.iter();
            fingers.all(|contact| contact.identity != *identity)
        };
        self.fingers.push(Contact {
            finger,
            identity: (0..).find(is_free).unwrap_or_default(),
            x,
            y,
        });
        let index = self.fingers.len() - 1;
        if index == 0 {
            self.down_time = now();
            let under = state.window_at(task, x, y);
            self.target = under.map(|window| window.client.0.clone());
            self.tell_outside(state, task);
            self.tell_touch(state, DOWN);
        } else {
            self.tell_touch(state, POINTER_DOWN | (index as i32) << INDEX_SHIFT);
        }
    }

    fn lift(&mut self, state: &State, finger: Finger) {
        let found = self
            .fingers
            .iter()
            .position(|contact| contact.finger == finger);
        let Some(index) = found else {
            return;
        };
        if self.fingers.len() == 1 {
            self.tell_touch(state, UP);
            self.target = None;
        } else {
            self.tell_touch(state, POINTER_UP | (index as i32) << INDEX_SHIFT);
        }
        self.fingers.remove(index);
    }

    fn key(&mut self, state: &State, key: u32, code: i32, modifiers: i32, is_pressed: bool) {
        let repeat = match (is_pressed, self.held_key) {
            (true, Some((held, count))) if held == key => count + 1,
            _ => 0,
        };
        if is_pressed {
            if repeat == 0 {
                self.key_down_time = now();
            }
            self.held_key = Some((key, repeat));
        } else {
            self.held_key = None;
        }
        let focused = state
            .focused_window
            .as_ref()
            .and_then(|client| state.window(client));
        tracing::trace!(key, code, is_pressed, has_window = focused.is_some(), "key");
        if let Some(window) = focused {
            window.tell_key(Press {
                device: KEYBOARD_DEVICE,
                source: KEYBOARD,
                code,
                scan: key,
                is_pressed,
                repeat,
                modifiers: self.modifiers | modifiers,
                down_time: self.key_down_time,
                is_replacement: false,
            });
        }
    }
}

impl State {
    fn focused(&self) -> Option<&Window> {
        self.window(self.focused_window.as_ref()?)
    }
}

impl System {
    pub(crate) fn press_gamepad(&self, device: i32, code: i32, is_pressed: bool) {
        let state = self.state.lock();
        if let Some(window) = state.focused() {
            window.tell_key(Press {
                device,
                source: GAMEPAD,
                code,
                scan: 0,
                is_pressed,
                repeat: 0,
                modifiers: 0,
                down_time: now(),
                is_replacement: false,
            });
        }
    }

    pub(crate) fn move_sticks(&self, stick: &Stick<'_>) {
        if let Some(window) = self.state.lock().focused() {
            window.tell_sticks(stick);
        }
    }

    pub(crate) fn capture_pointer(&self, channel: &Binder, captures: bool) {
        let mut state = self.state.lock();
        let window = state
            .windows
            .iter()
            .find(|window| window.channel.as_ref() == Some(channel));
        let Some((client, task)) = window.map(|window| (window.client.0.clone(), window.task))
        else {
            return;
        };
        let wanted = (client.clone(), task);
        let is_captor = state.gestures.captor.as_ref() == Some(&wanted);
        let is_focused = state.focused_window.as_ref() == Some(&client);
        if captures == is_captor || captures && !is_focused {
            return;
        }
        let mut gestures = std::mem::take(&mut state.gestures);
        gestures.let_go(&state);
        gestures.captor = captures.then_some(wanted);
        state.gestures = gestures;
        self.desktop.hold_pointer(task, captures);
        if let Some(window) = state.window(&client) {
            window.tell_capture(captures);
        }
    }

    pub(crate) fn focus_task(&self, task: i32, is_focused: bool) {
        let mut state = self.state.lock();
        match is_focused {
            true => state.focused_task = Some(task),
            false if state.focused_task == Some(task) => state.focused_task = None,
            false => {}
        }
        self.follow_focus(&mut state);
    }

    pub(crate) fn follow_focus(&self, state: &mut State) {
        state.settle_focus();
        let focused = state.focused_window.clone();
        let lost = state
            .gestures
            .captor
            .take_if(|(captor, _)| Some(&*captor) != focused.as_ref());
        let Some((captor, task)) = lost else {
            return;
        };
        state.gestures.buttons = 0;
        self.desktop.hold_pointer(task, false);
        if let Some(window) = state.window(&captor) {
            window.tell_capture(false);
        }
    }
}
