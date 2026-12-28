use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;

use rand::RngExt as _;
use rikka_android_content::{Asking, Cell, Provider, Refusal, Table};
use rikka_android_types::{Bundle, Uri, Variant};
use rikka_sync::Mutex;
use sha2::{Digest as _, Sha256};

use crate::System;

pub(crate) const AUTHORITY: &str = "settings";
const ANDROID_ID: &str = "android_id";
const DEVICE_KEY: &str = "rikka/device_key";
const NAME: &str = "name";
const VALUE: &str = "value";

const DEFAULTS: [(&str, &str); 22] = [
    ("global/adb_enabled", "0"),
    ("global/airplane_mode_on", "0"),
    ("global/animator_duration_scale", "1.0"),
    ("global/transition_animation_scale", "1.0"),
    ("global/window_animation_scale", "1.0"),
    ("global/auto_time", "1"),
    ("global/device_name", "Rikka"),
    ("global/device_provisioned", "1"),
    ("global/development_settings_enabled", "0"),
    ("global/mobile_data", "0"),
    ("global/wifi_on", "1"),
    ("secure/default_input_method", "sh.rikka.input/.InputMethod"),
    (
        "secure/enabled_input_methods",
        "sh.rikka.input/.InputMethod",
    ),
    ("secure/show_ime_with_hard_keyboard", "0"),
    ("secure/navigation_mode", "2"),
    ("secure/user_setup_complete", "1"),
    ("secure/touch_exploration_enabled", "0"),
    ("system/accelerometer_rotation", "0"),
    ("system/font_scale", "1.0"),
    ("system/haptic_feedback_enabled", "0"),
    ("system/show_password", "1"),
    ("system/screen_off_timeout", "2147483647"),
];

/// The settings of the device, which apps read and some may change.
#[derive(Debug)]
pub(crate) struct Settings {
    file: PathBuf,
    values: Mutex<Values>,
}

#[derive(Debug, Default)]
struct Values {
    current: BTreeMap<String, String>,
    /// What apps have changed, which lasts.
    changed: BTreeMap<String, String>,
}

impl Settings {
    pub(crate) fn load(file: PathBuf) -> crate::Result<Self> {
        let changed: BTreeMap<String, String> = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(error.into()),
        };
        let defaults = DEFAULTS.map(|(name, value)| (name.to_owned(), value.to_owned()));
        let mut current = BTreeMap::from(defaults);
        current.extend(changed.clone());
        let values = Values { current, changed };
        let settings = Self {
            file,
            values: Mutex::new(values),
        };
        if settings.get(DEVICE_KEY).is_none() {
            let key: u128 = rand::rng().random();
            settings.change(DEVICE_KEY, Some(format!("{key:032x}")));
        }
        Ok(settings)
    }

    /// Sets what follows the desktop and is asked for anew the next time.
    pub(crate) fn set(&self, name: &str, value: impl Into<String>) {
        self.values
            .lock()
            .current
            .insert(name.to_owned(), value.into());
    }

    fn get(&self, name: &str) -> Option<String> {
        self.values.lock().current.get(name).cloned()
    }

    fn change(&self, name: &str, value: Option<String>) {
        let mut values = self.values.lock();
        match value {
            Some(value) => {
                values.current.insert(name.to_owned(), value.clone());
                values.changed.insert(name.to_owned(), value);
            }
            None => {
                values.current.remove(name);
                values.changed.remove(name);
            }
        }
        let saved = serde_json::to_vec(&values.changed)
            .map_err(io::Error::other)
            .and_then(|bytes| rikka_fs::Replace::new(&self.file).private().write(bytes));
        if let Err(error) = saved {
            tracing::error!(%error, "failed to keep settings");
        }
    }

    fn of_table(&self, table: &str) -> Vec<(String, String)> {
        let prefix = format!("{table}/");
        let values = self.values.lock();
        let of_table = values.current.iter().filter_map(|(name, value)| {
            Some((name.strip_prefix(&prefix)?.to_owned(), value.clone()))
        });
        of_table.collect()
    }
}

/// Offers the settings as a table of names and values.
pub(crate) struct SettingsProvider(pub(crate) Arc<System>);

impl SettingsProvider {
    /// A number for this device that differs from app to app, so that these
    /// cannot tell each other whose device it is.
    fn device_number(&self, user: u32) -> Option<String> {
        let key = self.0.settings.get(DEVICE_KEY)?;
        let package = self.0.package_of(user)?;
        let mut digest = Sha256::new();
        digest.update(key.as_bytes());
        digest.update(package.as_bytes());
        let digest = digest.finalize();
        Some(
            digest[..8]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }

    fn read(&self, table: &str, name: &str, user: u32) -> Option<String> {
        match (table, name) {
            ("secure", ANDROID_ID) => self.device_number(user),
            _ => self.0.settings.get(&format!("{table}/{name}")),
        }
    }

    fn check_change(&self, table: &str, user: u32) -> Result<(), Refusal> {
        let permission = match table {
            "system" => "android.permission.WRITE_SETTINGS",
            _ => "android.permission.WRITE_SECURE_SETTINGS",
        };
        match self.0.is_permitted(permission, user) {
            true => Ok(()),
            false => Err(Refusal::Forbidden(format!("{permission} is needed"))),
        }
    }

    fn change(&self, table: &str, name: &str, value: Option<String>) {
        self.0.settings.change(&format!("{table}/{name}"), value);
        let address = Uri(format!("content://{AUTHORITY}/{table}/{name}"));
        self.0.content_changed(&address);
    }
}

fn parts(address: &Uri) -> Option<(&str, Option<&str>)> {
    let path = address.path()?.trim_matches('/');
    Some(match path.split_once('/') {
        Some((table, name)) => (table, Some(name)),
        None => (path, None),
    })
}

impl Provider for SettingsProvider {
    fn query(
        &self,
        asking: &Asking,
        address: &Uri,
        columns: Option<&[String]>,
        _: Option<&Bundle>,
    ) -> Result<Table, Refusal> {
        let mut found = match columns {
            Some(columns) => Table::new(columns.iter().cloned()),
            None => Table::new([NAME, VALUE]),
        };
        let mut add = |name: &str, value: String| {
            found.add(|column| match column {
                NAME => name.into(),
                VALUE => value.as_str().into(),
                _ => Cell::Null,
            });
        };
        match parts(address) {
            Some((table, Some(name))) => {
                if let Some(value) = self.read(table, name, asking.caller.user) {
                    add(name, value);
                }
            }
            Some((table, None)) => {
                let values = self.0.settings.of_table(table);
                values
                    .into_iter()
                    .for_each(|(name, value)| add(&name, value));
            }
            None => {}
        }
        Ok(found)
    }

    fn kind(&self, _: &Asking, _: &Uri) -> Result<Option<String>, Refusal> {
        Ok(None)
    }

    fn open(&self, _: &Asking, address: &Uri, _: &str) -> Result<OwnedFd, Refusal> {
        Err(Refusal::NotFound(address.0.clone()))
    }

    fn call(
        &self,
        asking: &Asking,
        method: &str,
        argument: Option<&str>,
        extras: Option<&Bundle>,
    ) -> Result<Option<Bundle>, Refusal> {
        let user = asking.caller.user;
        let name = argument.unwrap_or_default();
        let Some((action, table)) = method.split_once('_') else {
            return Err(Refusal::Unsupported);
        };
        Ok(Some(match action {
            "GET" => {
                let value = self.read(table, name, user);
                Bundle::new().with(VALUE, value.map_or(Variant::Null, Variant::Text))
            }
            "PUT" | "DELETE" => {
                self.check_change(table, user)?;
                let value = extras.and_then(|extras| extras.text(VALUE));
                self.change(table, name, value.filter(|_| action == "PUT"));
                Bundle::new()
            }
            "LIST" => {
                let values = self.0.settings.of_table(table).into_iter();
                let lines = values.map(|(name, value)| format!("{name}={value}"));
                Bundle::new().with("result_settings_list", Variant::Texts(lines.collect()))
            }
            _ => return Err(Refusal::Unsupported),
        }))
    }
}
