use std::sync::Arc;
use std::thread;

use futures_util::StreamExt as _;
use rikka_android_binder::{Caller, Reader, Result, Writer};
use rikka_android_interfaces::android::os::IBatteryPropertiesRegistrar;
use rikka_android_types::{Bundle, Intent, Variant};
use rikka_battery::{Battery, Charge, State};
use rikka_worker::block_on;

use crate::System;
use crate::packages::ANY_USER_GRANT;

const THREAD: &str = "rikka-android-battery";
pub(crate) const BATTERY_CHANGED: &str = "android.intent.action.BATTERY_CHANGED";
const POWER_CONNECTED: &str = "android.intent.action.ACTION_POWER_CONNECTED";
const POWER_DISCONNECTED: &str = "android.intent.action.ACTION_POWER_DISCONNECTED";
const WHOLE: i32 = 100;

const CHARGING: i32 = 2;
const DISCHARGING: i32 = 3;
const NOT_CHARGING: i32 = 4;
const FULL: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Power {
    has_battery: bool,
    level: i32,
    status: i32,
    is_plugged: bool,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            has_battery: false,
            level: WHOLE,
            status: FULL,
            is_plugged: true,
        }
    }
}

impl From<&State> for Power {
    fn from(state: &State) -> Self {
        let Some(reading) = &state.main else {
            return Self::default();
        };
        Self {
            has_battery: true,
            level: reading.charge.round().clamp(0.0, WHOLE as f32) as i32,
            status: match reading.state {
                Charge::Charging => CHARGING,
                Charge::Full => FULL,
                _ if state.on_battery => DISCHARGING,
                _ => NOT_CHARGING,
            },
            is_plugged: !state.on_battery,
        }
    }
}

impl Power {
    pub(crate) fn intent(self) -> Intent {
        const PLUGGED_IN: i32 = 1;
        const GOOD: i32 = 2;
        const LOW: i32 = 15;
        let plugged = if self.is_plugged { PLUGGED_IN } else { 0 };
        let is_low = !self.is_plugged && self.level <= LOW;
        let mut intent = Intent::new(BATTERY_CHANGED);
        intent.extras = Some(
            Bundle::new()
                .with("present", Variant::Bool(self.has_battery))
                .with("level", Variant::Int(self.level))
                .with("scale", Variant::Int(WHOLE))
                .with("status", Variant::Int(self.status))
                .with("health", Variant::Int(GOOD))
                .with("battery_low", Variant::Bool(is_low))
                .with("plugged", Variant::Int(plugged)),
        );
        intent
    }
}

impl System {
    pub(crate) fn serve_battery(self: &Arc<Self>) -> std::io::Result<()> {
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let battery = Battery::start();
                let mut changes = Box::pin(battery.changes());
                while let Some(state) = block_on(changes.next()) {
                    match system.upgrade() {
                        Some(system) => system.power_changed(Power::from(&state)),
                        None => return,
                    }
                }
            })
            .map(drop)
    }

    fn power_changed(self: &Arc<Self>, power: Power) {
        let before = std::mem::replace(&mut *self.power.lock(), power);
        if power == before {
            return;
        }
        let system = Caller {
            process: Self::PROCESS,
            user: ANY_USER_GRANT,
        };
        self.broadcast(system, &power.intent(), None, None);
        if power.is_plugged != before.is_plugged {
            let action = match power.is_plugged {
                true => POWER_CONNECTED,
                false => POWER_DISCONNECTED,
            };
            self.broadcast(system, &Intent::new(action), None, None);
        }
    }
}

pub(crate) struct BatteryProperties(pub(crate) Arc<System>);

impl IBatteryPropertiesRegistrar for BatteryProperties {
    fn get_property(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        const CAPACITY: i32 = 4;
        const STATUS: i32 = 6;
        const KNOWN: i32 = 0;
        const UNKNOWN: i32 = -1;
        let power = *self.0.power.lock();
        let (result, value) = match data.i32()? {
            CAPACITY => (KNOWN, power.level.into()),
            STATUS => (KNOWN, power.status.into()),
            _ => (UNKNOWN, i64::MIN),
        };
        answer.i32(result);
        answer.bool(true);
        answer.i64(value);
        answer.string8(None);
        Ok(())
    }
}
