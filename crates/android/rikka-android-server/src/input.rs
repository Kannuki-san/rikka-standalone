use std::os::fd::AsFd as _;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_android_binder::Binder;
use rikka_android_desktop::{Input, Scroll};
use rikka_android_keyboard::Modifiers;
use rustix::net::{RecvFlags, SendFlags};

use crate::System;
use crate::keyboard::Stroke;
use crate::system::State;
use crate::vsync::now;
use crate::windows::Window;

const KEY: u32 = 0;
const MOTION: u32 = 1;
const FOCUS: u32 = 3;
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

const X: u32 = 0;
const Y: u32 = 1;
const PRESSURE: u32 = 2;
const SIZE: u32 = 3;
const VERTICAL_SCROLL: u32 = 9;
const HORIZONTAL_SCROLL: u32 = 10;

const NOT_FOCUSABLE: i32 = 1 << 3;
const NOT_TOUCHABLE: i32 = 1 << 4;
const NOT_TOUCH_MODAL: i32 = 1 << 5;
const WATCHES_OUTSIDE: i32 = 1 << 18;

static SEQUENCE: AtomicU32 = AtomicU32::new(1);

/// A finger or the pointer, where it is in the window of its task.
#[derive(Clone, Copy, Debug)]
struct Contact {
    identity: i32,
    x: f64,
    y: f64,
}

/// What the person is in the middle of doing.
#[derive(Debug, Default)]
pub(crate) struct Gestures {
    /// Bits for the buttons that are held.
    buttons: i32,
    pointer: Option<(f64, f64)>,
    modifiers: i32,
    /// The window that gets all of a gesture, by the binder of its app.
    target: Option<Binder>,
    hovered: Option<Binder>,
    down_time: i64,
    fingers: Vec<Contact>,
    moved: bool,
    key_down_time: i64,
    held_key: Option<(u32, i32)>,
}

struct Motion<'a> {
    action: i32,
    button: i32,
    buttons: i32,
    modifiers: i32,
    down_time: i64,
    is_touch: bool,
    contacts: &'a [Contact],
    scroll: Scroll,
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
}

impl Window {
    /// Hands a message to the app, and takes in what it says of older ones.
    fn send(&self, message: &Message) {
        let Some(input) = &self.input else {
            return;
        };
        let mut answer = [0; 256];
        while rustix::net::recv(input.as_fd(), &mut answer[..], RecvFlags::DONTWAIT).is_ok() {}
        let flags = SendFlags::DONTWAIT | SendFlags::NOSIGNAL;
        if let Err(error) = rustix::net::send(input.as_fd(), &message.0, flags) {
            tracing::debug!(%error, "app takes no input");
        }
    }

    pub(crate) fn tell_focus(&self, has_focus: bool) {
        let mut message = Message::new(FOCUS, FOCUS_LEN);
        message.bytes(4, &[has_focus.into()]);
        self.send(&message);
    }

    fn tell_motion(&self, motion: &Motion<'_>) {
        let count = motion.contacts.len();
        let mut message = Message::new(MOTION, MOTION_LEN + POINTER_LEN * count);
        let (device, source, tool) = match motion.is_touch {
            true => (TOUCH_DEVICE, TOUCHSCREEN, FINGER),
            false => (POINTER_DEVICE, MOUSE, MOUSE_TOOL),
        };
        message.i32(4, count as i32);
        message.i64(8, now());
        message.i32(16, device);
        message.i32(20, source);
        message.i32(60, motion.action);
        message.i32(64, motion.button);
        message.i32(72, motion.modifiers);
        message.i32(76, motion.buttons);
        message.i64(88, motion.down_time);
        message.f32(96, 1.0);
        message.f32(108, 1.0);
        message.f32(112, -self.frame.left as f32);
        message.f32(116, -self.frame.top as f32);
        message.f32(120, 1.0);
        message.f32(124, 1.0);
        let cursor = motion.contacts.first().filter(|_| !motion.is_touch);
        message.f32(128, cursor.map_or(f32::NAN, |cursor| cursor.x as f32));
        message.f32(132, cursor.map_or(f32::NAN, |cursor| cursor.y as f32));
        message.f32(136, 1.0);
        message.f32(148, 1.0);
        for (index, contact) in motion.contacts.iter().enumerate() {
            let at = MOTION_LEN + index * POINTER_LEN;
            message.i32(at, contact.identity);
            message.i32(at + 4, tool);
            let is_pressed = motion.is_touch || motion.buttons != 0;
            let axes = [
                (X, contact.x as f32),
                (Y, contact.y as f32),
                (PRESSURE, if is_pressed { 1.0 } else { 0.0 }),
                (SIZE, 1.0),
                (VERTICAL_SCROLL, -motion.scroll.vertical as f32),
                (HORIZONTAL_SCROLL, motion.scroll.horizontal as f32),
            ];
            let set = axes
                .iter()
                .filter(|(axis, value)| *axis <= Y || *value != 0.0);
            let mut bits = 0_u64;
            for (place, (axis, value)) in set.enumerate() {
                bits |= 1 << 63 >> axis;
                message.f32(at + 16 + place * 4, *value);
            }
            message.bytes(at + 8, &bits.to_le_bytes());
        }
        self.send(&message);
    }

    fn tell_key(
        &self,
        code: i32,
        scan: u32,
        is_pressed: bool,
        repeat: i32,
        modifiers: i32,
        down: i64,
    ) {
        let mut message = Message::new(KEY, KEY_LEN);
        message.i64(8, now());
        message.i32(16, KEYBOARD_DEVICE);
        message.i32(20, KEYBOARD);
        message.i32(60, if is_pressed { DOWN } else { UP });
        message.i32(68, code);
        message.i32(72, scan as i32);
        message.i32(76, modifiers);
        message.i32(80, repeat);
        message.i64(88, down);
        self.send(&message);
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

/// The bit Android has for a button of the pointer.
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
    fn window(&self, client: &Binder) -> Option<&Window> {
        self.windows
            .iter()
            .find(|window| window.client.0 == *client)
    }

    /// The window of a task under a place, as input sees it.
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

    /// The window of a task that the keyboard belongs to.
    pub(crate) fn focusable_window(&self, task: i32) -> Option<&Window> {
        self.windows.iter().rev().find(|window| {
            window.task == task && window.is_visible && window.attributes.flags & NOT_FOCUSABLE == 0
        })
    }

    /// Lets the window that should have the keyboard know, and the one that
    /// had it.
    pub(crate) fn settle_focus(&mut self) {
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
                    window.tell_motion(&gestures.pointer_motion(HOVER_EXIT, 0));
                }
                gestures.pointer = None;
            }
            Input::Button {
                button, is_pressed, ..
            } => gestures.press(state, task, button_bit(button), is_pressed),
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
            Input::TouchDown { finger, x, y, .. } => gestures.touch(state, task, finger, x, y),
            Input::TouchMoved { finger, x, y, .. } => {
                let moved = gestures
                    .fingers
                    .iter_mut()
                    .find(|contact| contact.identity == finger);
                if let Some(contact) = moved {
                    (contact.x, contact.y) = (x, y);
                    gestures.moved = true;
                }
            }
            Input::TouchUp { finger, .. } => gestures.lift(state, finger),
            Input::TouchFrame => {
                if std::mem::take(&mut gestures.moved) {
                    gestures.tell_touch(state, MOVE);
                }
            }
            Input::TouchCanceled => {
                gestures.tell_touch(state, CANCEL);
                gestures.fingers.clear();
                gestures.target = None;
            }
        }
        state.gestures = gestures;
    }
}

const NO_CONTACT: &[Contact] = &[];

impl Gestures {
    /// The window under the pointer, or the one that has all of a gesture.
    pub(crate) fn pointed_window(&self) -> Option<&Binder> {
        self.target.as_ref().or(self.hovered.as_ref())
    }

    fn contact(&self) -> Contact {
        let (x, y) = self.pointer.unwrap_or_default();
        Contact { identity: 0, x, y }
    }

    fn pointer_motion(&self, action: i32, button: i32) -> Motion<'static> {
        Motion {
            action,
            button,
            buttons: self.buttons,
            modifiers: self.modifiers,
            down_time: self.down_time,
            is_touch: false,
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

    fn point(&mut self, state: &State, task: i32, x: f64, y: f64) {
        if let Some(target) = &self.target {
            if let Some(window) = state.window(target) {
                self.tell_pointer(window, MOVE, 0);
            }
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

    fn press(&mut self, state: &State, task: i32, bit: i32, is_pressed: bool) {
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

    /// Lets windows know of a press beside them that asked for it.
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
            is_touch: true,
            contacts: &self.fingers,
            ..self.pointer_motion(action, 0)
        });
    }

    fn touch(&mut self, state: &State, task: i32, finger: i32, x: f64, y: f64) {
        let contact = Contact {
            identity: finger,
            x,
            y,
        };
        self.fingers.push(contact);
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

    fn lift(&mut self, state: &State, finger: i32) {
        let found = self
            .fingers
            .iter()
            .position(|contact| contact.identity == finger);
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
            let down = self.key_down_time;
            let modifiers = self.modifiers | modifiers;
            window.tell_key(code, key, is_pressed, repeat, modifiers, down);
        }
    }
}

impl System {
    pub(crate) fn focus_task(&self, task: i32, is_focused: bool) {
        let mut state = self.state.lock();
        match is_focused {
            true => state.focused_task = Some(task),
            false if state.focused_task == Some(task) => state.focused_task = None,
            false => {}
        }
        state.settle_focus();
    }
}
