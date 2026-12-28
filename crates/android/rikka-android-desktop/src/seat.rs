use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use rikka_wayland_client::wl_keyboard::{self, WlKeyboard};
use rikka_wayland_client::wl_pointer::{self, WlPointer};
use rikka_wayland_client::wl_seat::{Capability, WlSeat};
use rikka_wayland_client::wl_touch::{self, WlTouch};

use crate::desktop::State;
use crate::{Event, Input, Scroll};

const MODIFIER_KEYS: [u32; 11] = [29, 42, 54, 56, 58, 69, 70, 97, 100, 125, 126];
const NOTCH: f64 = 120.0;
/// How far a touchpad moves for what a notch of a wheel scrolls.
const NOTCH_LEN: f64 = 15.0;

/// What the person uses, and which windows that goes to.
#[derive(Default)]
pub(crate) struct Seat {
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    touch: Option<WlTouch>,
    pointed: Option<i32>,
    focused: Option<i32>,
    touched: Option<i32>,
    scroll: Scroll,
    has_notches: bool,
    scroll_time: u32,
    rate: Option<Rate>,
    held: Option<Held>,
}

#[derive(Clone, Copy)]
struct Rate {
    delay: Duration,
    gap: Duration,
}

/// A key that is told again and again until it is let go.
struct Held {
    key: u32,
    time: u32,
    due: Instant,
    gap: Duration,
}

impl Seat {
    pub(crate) fn repeat_due(&self) -> Option<Instant> {
        self.held.as_ref().map(|held| held.due)
    }

    fn hold(&mut self, key: u32, time: u32) {
        if MODIFIER_KEYS.contains(&key) {
            return;
        }
        self.held = self.rate.map(|rate| Held {
            key,
            time,
            due: Instant::now() + rate.delay,
            gap: rate.gap,
        });
    }

    pub(crate) fn fit(&mut self, seat: &WlSeat, capabilities: Capability) {
        if capabilities.contains(Capability::POINTER) && self.pointer.is_none() {
            self.pointer = Some(seat.get_pointer());
        }
        if capabilities.contains(Capability::KEYBOARD) && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard());
        }
        if capabilities.contains(Capability::TOUCH) && self.touch.is_none() {
            self.touch = Some(seat.get_touch());
        }
    }
}

fn keymap(file: OwnedFd, size: u32) -> std::io::Result<String> {
    let mut text = vec![0; size as usize];
    let len = rustix::io::pread(&file, &mut text[..], 0)?;
    text.truncate(len);
    while text.pop_if(|byte| *byte == 0).is_some() {}
    String::from_utf8(text).map_err(std::io::Error::other)
}

impl State {
    /// Tells a held key again if it is time.
    pub(crate) fn repeat_key(&mut self, now: Instant) {
        let Some(held) = self.seat.held.as_mut().filter(|held| held.due <= now) else {
            return;
        };
        held.due = now + held.gap;
        held.time = held.time.wrapping_add(held.gap.as_millis() as u32);
        let input = Input::Key {
            time: held.time,
            key: held.key,
            is_pressed: true,
        };
        self.give(self.seat.focused, input);
    }

    fn give(&self, window: Option<i32>, input: Input) {
        if let Some(window) = window {
            self.tell(Event::Input { window, input });
        }
    }

    pub(crate) fn hear_pointer(&mut self, event: wl_pointer::Event) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                self.seat.pointed = surface.key::<u32>().map(|key| key as i32);
                let (x, y) = (surface_x, surface_y);
                self.give(self.seat.pointed, Input::PointerMoved { time: 0, x, y });
            }
            wl_pointer::Event::Leave { .. } => {
                let window = self.seat.pointed.take();
                self.give(window, Input::PointerLeft { time: 0 });
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                let (x, y) = (surface_x, surface_y);
                self.give(self.seat.pointed, Input::PointerMoved { time, x, y });
            }
            wl_pointer::Event::Button {
                time,
                button,
                state,
                ..
            } => {
                let is_pressed = state == Ok(wl_pointer::ButtonState::Pressed);
                let input = Input::Button {
                    time,
                    button,
                    is_pressed,
                };
                self.give(self.seat.pointed, input);
            }
            wl_pointer::Event::AxisValue120 { axis, value120 } => {
                self.seat.has_notches = true;
                self.scrolled(axis == Ok(wl_pointer::Axis::VerticalScroll), f64::from(value120) / NOTCH);
            }
            wl_pointer::Event::Axis { time, axis, value } => {
                self.seat.scroll_time = time;
                if !self.seat.has_notches {
                    self.scrolled(axis == Ok(wl_pointer::Axis::VerticalScroll), value / NOTCH_LEN);
                }
            }
            wl_pointer::Event::Frame => {
                self.seat.has_notches = false;
                let scroll = std::mem::take(&mut self.seat.scroll);
                if scroll != Scroll::default() {
                    let time = self.seat.scroll_time;
                    self.give(self.seat.pointed, Input::Scrolled { time, scroll });
                }
            }
            _ => {}
        }
    }

    fn scrolled(&mut self, is_vertical: bool, notches: f64) {
        match is_vertical {
            true => self.seat.scroll.vertical += notches,
            false => self.seat.scroll.horizontal += notches,
        }
    }

    pub(crate) fn hear_keyboard(&mut self, event: wl_keyboard::Event) {
        let focus = |window, is_focused| Event::Focused { window, is_focused };
        match event {
            wl_keyboard::Event::Enter { surface, .. } => {
                self.seat.focused = surface.key::<u32>().map(|key| key as i32);
                if let Some(window) = self.seat.focused {
                    self.tell(focus(window, true));
                }
            }
            wl_keyboard::Event::Keymap { fd, size, .. } => match keymap(fd, size) {
                Ok(keymap) => self.tell(Event::Keymap(keymap)),
                Err(error) => tracing::error!(%error, "failed to read keymap"),
            },
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                self.seat.rate = u64::try_from(rate).ok().filter(|rate| *rate > 0).map(|rate| Rate {
                    delay: Duration::from_millis(delay.max(0) as u64),
                    gap: Duration::from_micros(1_000_000 / rate),
                });
            }
            wl_keyboard::Event::Leave { .. } => {
                self.seat.held = None;
                if let Some(window) = self.seat.focused.take() {
                    self.tell(focus(window, false));
                }
            }
            wl_keyboard::Event::Key {
                time, key, state, ..
            } => {
                let is_pressed = matches!(
                    state,
                    Ok(wl_keyboard::KeyState::Pressed | wl_keyboard::KeyState::Repeated)
                );
                match is_pressed {
                    true => self.seat.hold(key, time),
                    false => {
                        self.seat.held.take_if(|held| held.key == key);
                    }
                }
                let input = Input::Key {
                    time,
                    key,
                    is_pressed,
                };
                self.give(self.seat.focused, input);
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_locked,
                group,
                ..
            } => {
                let input = Input::Modifiers {
                    held: mods_depressed,
                    locked: mods_locked,
                    layout: group,
                };
                self.give(self.seat.focused, input);
            }
            _ => {}
        }
    }

    pub(crate) fn hear_touch(&mut self, event: wl_touch::Event) {
        match event {
            wl_touch::Event::Down {
                time,
                surface,
                id,
                x,
                y,
                ..
            } => {
                self.seat.touched = surface.key::<u32>().map(|key| key as i32);
                let finger = id;
                self.give(self.seat.touched, Input::TouchDown { time, finger, x, y });
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                let finger = id;
                self.give(self.seat.touched, Input::TouchMoved { time, finger, x, y });
            }
            wl_touch::Event::Up { time, id, .. } => {
                self.give(self.seat.touched, Input::TouchUp { time, finger: id });
            }
            wl_touch::Event::Frame => self.give(self.seat.touched, Input::TouchFrame),
            wl_touch::Event::Cancel => {
                let window = self.seat.touched.take();
                self.give(window, Input::TouchCanceled);
            }
            _ => {}
        }
    }
}
