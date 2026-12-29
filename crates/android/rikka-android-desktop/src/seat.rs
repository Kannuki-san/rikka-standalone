use std::os::fd::OwnedFd;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use rikka_wayland_client::Route;
use rikka_wayland_client::wl_keyboard::{self, WlKeyboard};
use rikka_wayland_client::wl_pointer::{self, WlPointer};
use rikka_wayland_client::wl_seat::{Capability, WlSeat};
use rikka_wayland_client::wl_touch::{self, WlTouch};

use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::zwp_locked_pointer_v1::ZwpLockedPointerV1;
use rikka_wayland_client::zwp_pointer_constraints_v1::Lifetime;
use rikka_wayland_client::zwp_relative_pointer_v1::{self, ZwpRelativePointerV1};

use crate::desktop::Globals;
use crate::fit::Fit;
use crate::{Event, Input, Scroll};

const MODIFIER_KEYS: [u32; 11] = [29, 42, 54, 56, 58, 69, 70, 97, 100, 125, 126];
const NOTCH: f64 = 120.0;
const NOTCH_LEN: f64 = 15.0;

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
    grip: Option<Grip>,
}

struct Grip {
    window: Option<i32>,
    locked: ZwpLockedPointerV1,
    pushes: ZwpRelativePointerV1,
}

impl Drop for Grip {
    fn drop(&mut self) {
        self.locked.destroy();
        self.pushes.destroy();
    }
}

#[derive(Clone, Copy)]
struct Rate {
    delay: Duration,
    gap: Duration,
}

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

    fn hold_key(&mut self, key: u32, time: u32) {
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

    pub(crate) fn hold(&mut self, globals: &Globals, route: &Route, surface: Option<&WlSurface>) {
        self.grip = None;
        let (Some(pointer), Some(surface)) = (&self.pointer, surface) else {
            return;
        };
        if let (Some(constraints), Some(pushes)) = (&globals.constraints, &globals.pushes) {
            let locked = constraints.lock_pointer(surface, pointer, None, Lifetime::Persistent);
            let pushes = pushes.via(route).get_relative_pointer(pointer);
            self.grip = Some(Grip {
                window: surface.key::<u32>().map(|key| key as i32),
                locked,
                pushes: match pointer.key::<u32>() {
                    Some(name) => pushes.with_key(name),
                    None => pushes,
                },
            });
        }
    }

    pub(crate) fn hear_pushes(
        &self,
        event: zwp_relative_pointer_v1::Event,
        events: &Sender<Event>,
    ) {
        let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        else {
            return;
        };
        let window = self.grip.as_ref().and_then(|grip| grip.window);
        let (x, y) = (dx_unaccel, dy_unaccel);
        give(events, window, Input::PointerPushed { x, y });
    }

    pub(crate) fn fit(&mut self, seat: &WlSeat, capabilities: Capability) {
        let Some(name) = seat.key::<u32>() else {
            return;
        };
        if capabilities.contains(Capability::POINTER) && self.pointer.is_none() {
            self.pointer = Some(seat.get_pointer().with_key(name));
        }
        if capabilities.contains(Capability::KEYBOARD) && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard().with_key(name));
        }
        if capabilities.contains(Capability::TOUCH) && self.touch.is_none() {
            self.touch = Some(seat.get_touch().with_key(name));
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

fn tell(events: &Sender<Event>, event: Event) {
    let _ = events.send(event);
}

fn give(events: &Sender<Event>, window: Option<i32>, input: Input) {
    if let Some(window) = window {
        tell(events, Event::Input { window, input });
    }
}

impl Seat {
    pub(crate) fn repeat(&mut self, now: Instant, events: &Sender<Event>) {
        let Some(held) = self.held.as_mut().filter(|held| held.due <= now) else {
            return;
        };
        held.due = now + held.gap;
        held.time = held.time.wrapping_add(held.gap.as_millis() as u32);
        let input = Input::Key {
            time: held.time,
            key: held.key,
            is_pressed: true,
        };
        give(events, self.focused, input);
    }

    pub(crate) fn hear_pointer(
        &mut self,
        event: wl_pointer::Event,
        fit: impl Fn(Option<i32>) -> Fit,
        events: &Sender<Event>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                self.pointed = surface.key::<u32>().map(|key| key as i32);
                let (x, y) = fit(self.pointed).to_pixels(surface_x, surface_y);
                give(events, self.pointed, Input::PointerMoved { time: 0, x, y });
            }
            wl_pointer::Event::Leave { .. } => {
                let window = self.pointed.take();
                give(events, window, Input::PointerLeft { time: 0 });
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                let (x, y) = fit(self.pointed).to_pixels(surface_x, surface_y);
                give(events, self.pointed, Input::PointerMoved { time, x, y });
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
                give(events, self.pointed, input);
            }
            wl_pointer::Event::AxisValue120 { axis, value120 } => {
                self.has_notches = true;
                self.scrolled(
                    axis == Ok(wl_pointer::Axis::VerticalScroll),
                    f64::from(value120) / NOTCH,
                );
            }
            wl_pointer::Event::Axis { time, axis, value } => {
                self.scroll_time = time;
                if !self.has_notches {
                    self.scrolled(
                        axis == Ok(wl_pointer::Axis::VerticalScroll),
                        value / NOTCH_LEN,
                    );
                }
            }
            wl_pointer::Event::Frame => {
                self.has_notches = false;
                let scroll = std::mem::take(&mut self.scroll);
                if scroll != Scroll::default() {
                    let time = self.scroll_time;
                    give(events, self.pointed, Input::Scrolled { time, scroll });
                }
            }
            _ => {}
        }
    }

    fn scrolled(&mut self, is_vertical: bool, notches: f64) {
        match is_vertical {
            true => self.scroll.vertical += notches,
            false => self.scroll.horizontal += notches,
        }
    }

    pub(crate) fn hear_keyboard(&mut self, event: wl_keyboard::Event, events: &Sender<Event>) {
        let focus = |window, is_focused| Event::Focused { window, is_focused };
        match event {
            wl_keyboard::Event::Enter { surface, .. } => {
                self.focused = surface.key::<u32>().map(|key| key as i32);
                if let Some(window) = self.focused {
                    tell(events, focus(window, true));
                }
            }
            wl_keyboard::Event::Keymap { fd, size, .. } => match keymap(fd, size) {
                Ok(keymap) => tell(events, Event::Keymap(keymap)),
                Err(error) => tracing::error!(%error, "failed to read keymap"),
            },
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                self.rate = u64::try_from(rate)
                    .ok()
                    .filter(|rate| *rate > 0)
                    .map(|rate| Rate {
                        delay: Duration::from_millis(delay.max(0) as u64),
                        gap: Duration::from_micros(1_000_000 / rate),
                    });
            }
            wl_keyboard::Event::Leave { .. } => {
                self.held = None;
                if let Some(window) = self.focused.take() {
                    tell(events, focus(window, false));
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
                    true => self.hold_key(key, time),
                    false => {
                        self.held.take_if(|held| held.key == key);
                    }
                }
                let input = Input::Key {
                    time,
                    key,
                    is_pressed,
                };
                give(events, self.focused, input);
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
                give(events, self.focused, input);
            }
            _ => {}
        }
    }

    pub(crate) fn hear_touch(
        &mut self,
        event: wl_touch::Event,
        fit: impl Fn(Option<i32>) -> Fit,
        events: &Sender<Event>,
    ) {
        match event {
            wl_touch::Event::Down {
                time,
                surface,
                id,
                x,
                y,
                ..
            } => {
                self.touched = surface.key::<u32>().map(|key| key as i32);
                let finger = id;
                let (x, y) = fit(self.touched).to_pixels(x, y);
                give(
                    events,
                    self.touched,
                    Input::TouchDown { time, finger, x, y },
                );
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                let finger = id;
                let (x, y) = fit(self.touched).to_pixels(x, y);
                give(
                    events,
                    self.touched,
                    Input::TouchMoved { time, finger, x, y },
                );
            }
            wl_touch::Event::Up { time, id, .. } => {
                give(events, self.touched, Input::TouchUp { time, finger: id });
            }
            wl_touch::Event::Frame => give(events, self.touched, Input::TouchFrame),
            wl_touch::Event::Cancel => {
                let window = self.touched.take();
                give(events, window, Input::TouchCanceled);
            }
            _ => {}
        }
    }
}
