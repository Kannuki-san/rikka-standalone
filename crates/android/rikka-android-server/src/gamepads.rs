use std::collections::BTreeMap;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rikka_android_binder::{Binder, Error, Reader, Result};
use rikka_android_types::Variant;
use rikka_gamepad::{Button, Event, Gamepads as Watch, Identity, Pad, Rumble};
use rikka_sync::{Condvar, Mutex};
use rustix::event::{EventfdFlags, eventfd};

use crate::System;
use crate::input::Stick;

const THREAD: &str = "rikka-android-gamepads";
const RUMBLE_THREAD: &str = "rikka-android-rumble";
const FIRST_DEVICE: i32 = 100;
const STRONG: i32 = 0;
const WEAK: i32 = 1;
pub(crate) const MOTORS: [i32; 2] = [STRONG, WEAK];

const KEYS: [(Button, i32); 11] = [
    (Button::A, 96),
    (Button::B, 97),
    (Button::X, 99),
    (Button::Y, 100),
    (Button::LeftShoulder, 102),
    (Button::RightShoulder, 103),
    (Button::LeftStick, 106),
    (Button::RightStick, 107),
    (Button::Start, 108),
    (Button::Back, 109),
    (Button::Guide, 110),
];

const X: u32 = 0;
const Y: u32 = 1;
const Z: u32 = 11;
const RZ: u32 = 14;
const HAT_X: u32 = 15;
const HAT_Y: u32 = 16;
const LEFT_TRIGGER: u32 = 17;
const RIGHT_TRIGGER: u32 = 18;
const GAS: u32 = 22;
const BRAKE: u32 = 23;
pub(crate) const STICKS: [u32; 6] = [X, Y, Z, RZ, HAT_X, HAT_Y];
pub(crate) const TRIGGERS: [u32; 4] = [LEFT_TRIGGER, RIGHT_TRIGGER, GAS, BRAKE];

#[derive(Clone, Debug)]
pub(crate) struct Gamepad {
    pub(crate) device: i32,
    pub(crate) place: i32,
    pub(crate) identity: Identity,
    pad: Pad,
}

#[derive(Clone, Copy, Debug)]
struct Step {
    strong: u16,
    weak: u16,
    lasts: Duration,
}

#[derive(Debug)]
struct Tremor {
    process: i32,
    device: i32,
    token: Option<Binder>,
    steps: Vec<Step>,
    at: usize,
    repeats_from: Option<usize>,
    until: Instant,
}

#[derive(Debug)]
pub(crate) struct Gamepads {
    all: Mutex<BTreeMap<u32, Gamepad>>,
    tremors: Mutex<Vec<Tremor>>,
    changed: Condvar,
    wanted: Mutex<Vec<Rumble>>,
    wake: OwnedFd,
}

fn axes(pad: &Pad) -> [(u32, f32); 10] {
    let side = |value: i16| (f32::from(value) / f32::from(i16::MAX)).max(-1.0);
    let part = |value: u8| f32::from(value) / f32::from(u8::MAX);
    let hat =
        |less, more| f32::from(i8::from(pad.is_pressed(more)) - i8::from(pad.is_pressed(less)));
    let [left, right] = pad.triggers.map(part);
    [
        (X, side(pad.left[0])),
        (Y, -side(pad.left[1])),
        (Z, side(pad.right[0])),
        (RZ, -side(pad.right[1])),
        (HAT_X, hat(Button::Left, Button::Right)),
        (HAT_Y, hat(Button::Up, Button::Down)),
        (LEFT_TRIGGER, left),
        (RIGHT_TRIGGER, right),
        (GAS, right),
        (BRAKE, left),
    ]
}

impl Gamepads {
    pub(crate) fn new() -> std::io::Result<Self> {
        Ok(Self {
            all: Mutex::default(),
            tremors: Mutex::default(),
            changed: Condvar::default(),
            wanted: Mutex::default(),
            wake: eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)?,
        })
    }

    pub(crate) fn all(&self) -> Vec<Gamepad> {
        self.all.lock().values().cloned().collect()
    }

    fn rumble(&self, device: i32, strong: u16, weak: u16) {
        let number = (device - FIRST_DEVICE) as u32;
        self.wanted.lock().push(Rumble {
            number,
            strong,
            weak,
        });
        if let Err(error) = rustix::io::write(&self.wake, &1u64.to_ne_bytes()) {
            tracing::error!(%error, "failed to wake thread of gamepads");
        }
    }

    fn take_wanted(&self) -> Vec<Rumble> {
        let mut count = [0; size_of::<u64>()];
        let _ = rustix::io::read(&self.wake, &mut count);
        std::mem::take(&mut self.wanted.lock())
    }

    pub(crate) fn vibrate(&self, process: i32, device: i32, token: Option<Binder>, effect: Effect) {
        let mut tremors = self.tremors.lock();
        tremors.retain(|tremor| tremor.device != device);
        if let Some(first) = effect.steps.first() {
            self.rumble(device, first.strong, first.weak);
            tremors.push(Tremor {
                process,
                device,
                token,
                until: Instant::now() + first.lasts,
                steps: effect.steps,
                at: 0,
                repeats_from: effect.repeats_from,
            });
        }
        self.changed.notify_all();
    }

    pub(crate) fn calm(&self, device: i32, token: Option<&Binder>) {
        self.end(|tremor| {
            tremor.device == device && (token.is_none() || tremor.token.as_ref() == token)
        });
    }

    pub(crate) fn forget_process(&self, process: i32) {
        self.end(|tremor| tremor.process == process);
    }

    fn end(&self, is_meant: impl Fn(&Tremor) -> bool) {
        let mut tremors = self.tremors.lock();
        for ended in tremors.extract_if(.., |tremor| is_meant(tremor)) {
            self.rumble(ended.device, 0, 0);
        }
    }

    pub(crate) fn is_vibrating(&self, device: i32) -> bool {
        self.tremors
            .lock()
            .iter()
            .any(|tremor| tremor.device == device)
    }

    fn go_on(&self) {
        let mut tremors = self.tremors.lock();
        loop {
            let now = Instant::now();
            tremors.retain_mut(|tremor| {
                if tremor.until > now {
                    return true;
                }
                tremor.at += 1;
                if tremor.at == tremor.steps.len()
                    && let Some(from) = tremor.repeats_from
                {
                    tremor.at = from;
                }
                let Some(step) = tremor.steps.get(tremor.at) else {
                    self.rumble(tremor.device, 0, 0);
                    return false;
                };
                self.rumble(tremor.device, step.strong, step.weak);
                tremor.until = now + step.lasts;
                true
            });
            tremors = match tremors.iter().map(|tremor| tremor.until).min() {
                Some(next) => {
                    let left = next.saturating_duration_since(now);
                    self.changed.wait_timeout(tremors, left).0
                }
                None => self.changed.wait(tremors),
            };
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Effect {
    steps: Vec<Step>,
    repeats_from: Option<usize>,
}

const LEAST_STEP: Duration = Duration::from_millis(10);

fn segment(parcel: &mut Reader) -> Result<(f32, Duration)> {
    const PREBAKED: i32 = 1;
    const PRIMITIVE: i32 = 2;
    const STEP: i32 = 3;
    const AS_USUAL: f32 = -1.0;
    const CLICK: (f32, Duration) = (0.6, Duration::from_millis(20));
    match parcel.i32()? {
        STEP => {
            let (amplitude, milliseconds) = (parcel.f32()?, parcel.i32()?);
            let amplitude = match amplitude {
                AS_USUAL => 1.0,
                given => given.clamp(0.0, 1.0),
            };
            Ok((amplitude, Duration::from_millis(milliseconds.max(0) as u64)))
        }
        PREBAKED => Ok(CLICK),
        PRIMITIVE => {
            let _primitive = parcel.i32()?;
            Ok((parcel.f32()?.clamp(0.0, 1.0), CLICK.1))
        }
        _ => Err(Error::Parcel),
    }
}

impl Effect {
    pub(crate) fn read(parcel: &mut Reader, motors: &[i32]) -> Result<Self> {
        const COMPOSED: i32 = 1;
        if parcel.i32()? != COMPOSED {
            return Err(Error::Parcel);
        }
        let segments = parcel.list(Variant::read)?;
        let repeat = parcel.i32()?;
        let steps = segments.into_iter().map(|written| {
            let Variant::Parcelable { contents, .. } = written else {
                return Err(Error::Parcel);
            };
            let (amplitude, lasts) = segment(&mut Reader::from(contents))?;
            let force = (amplitude * f32::from(u16::MAX)) as u16;
            let of = |motor| if motors.contains(&motor) { force } else { 0 };
            Ok(Step {
                strong: of(STRONG),
                weak: of(WEAK),
                lasts: lasts.max(LEAST_STEP),
            })
        });
        Ok(Self {
            steps: steps.collect::<Result<_>>()?,
            repeats_from: usize::try_from(repeat).ok(),
        })
    }

    pub(crate) fn read_combined(parcel: &mut Reader) -> Result<Self> {
        const FOR_ALL: i32 = 1;
        const FOR_EACH: i32 = 2;
        match parcel.i32()? {
            FOR_ALL => Self::read(parcel, &MOTORS),
            FOR_EACH => {
                let count = parcel.i32()?;
                let mut joined = Self::default();
                for _ in 0..count {
                    let motor = parcel.i32()?;
                    joined = joined.with(Self::read(parcel, &[motor])?);
                }
                Ok(joined)
            }
            _ => Err(Error::Parcel),
        }
    }

    fn with(mut self, other: Self) -> Self {
        if self.steps.len() < other.steps.len() {
            return other.with(self);
        }
        for (own, more) in self.steps.iter_mut().zip(&other.steps) {
            own.strong = own.strong.max(more.strong);
            own.weak = own.weak.max(more.weak);
        }
        self
    }
}

impl System {
    pub(crate) fn serve_gamepads(self: &Arc<Self>) -> std::io::Result<()> {
        let gamepads = Arc::clone(&self.gamepads);
        thread::Builder::new()
            .name(RUMBLE_THREAD.to_owned())
            .spawn(move || gamepads.go_on())?;
        let watch = match Watch::new() {
            Ok(watch) => watch,
            Err(error) => {
                tracing::info!(%error, "there are no gamepads here");
                return Ok(());
            }
        };
        let (gamepads, system) = (Arc::clone(&self.gamepads), Arc::downgrade(self));
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let wanted = || Some(gamepads.take_wanted());
                let ended = watch.run(gamepads.wake.as_fd(), wanted, |event| {
                    hear(&system, event);
                });
                if let Err(error) = ended {
                    tracing::error!(%error, "gamepads are heard no more");
                }
            })
            .map(drop)
    }
}

fn hear(system: &Weak<System>, event: Event) {
    let Some(system) = system.upgrade() else {
        return;
    };
    match event {
        Event::Arrived(number, identity, pad) => {
            tracing::info!(name = identity.name, "gamepad arrived");
            let mut all = system.gamepads.all.lock();
            let place = (1..).find(|place| all.values().all(|known| known.place != *place));
            all.insert(
                number,
                Gamepad {
                    device: FIRST_DEVICE + number as i32,
                    place: place.unwrap_or(1),
                    identity,
                    pad,
                },
            );
            drop(all);
            system.devices_changed();
        }
        Event::Left(number) => {
            let gone = system.gamepads.all.lock().remove(&number);
            if let Some(gone) = gone {
                system.gamepads.calm(gone.device, None);
                system.devices_changed();
            }
        }
        Event::Changed(number, pad) => system.gamepad_changed(number, pad),
        Event::Settled => {}
    }
}

impl System {
    fn gamepad_changed(&self, number: u32, pad: Pad) {
        let (device, before) = {
            let mut all = self.gamepads.all.lock();
            let Some(known) = all.get_mut(&number) else {
                return;
            };
            (known.device, std::mem::replace(&mut known.pad, pad))
        };
        for (button, code) in KEYS {
            let is_pressed = pad.is_pressed(button);
            if is_pressed != before.is_pressed(button) {
                self.press_gamepad(device, code, is_pressed);
            }
        }
        let axes = axes(&pad);
        if axes != self::axes(&before) {
            self.move_sticks(&Stick {
                device,
                axes: &axes,
            });
        }
    }
}
