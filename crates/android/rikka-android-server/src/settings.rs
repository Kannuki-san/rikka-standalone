use std::collections::BTreeMap;

use rikka_android_binder::{
    Call, Error, Object, Parcelable as _, Reader, Result, Stability, Writer,
};
use rikka_android_types::{Bundle, Variant};
use rikka_sync::Mutex;

pub(crate) const AUTHORITY: &str = "settings";
const PROVIDER: &str = "android.content.IContentProvider";
const FIRST: u32 = 1;
const GET_TYPE: u32 = FIRST + 1;
const CALL: u32 = FIRST + 20;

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
    values: Mutex<BTreeMap<String, String>>,
}

impl Settings {
    pub(crate) fn new() -> Self {
        let defaults = DEFAULTS.map(|(name, value)| (name.to_owned(), value.to_owned()));
        Self {
            values: Mutex::new(BTreeMap::from(defaults)),
        }
    }

    pub(crate) fn set(&self, name: &str, value: impl Into<String>) {
        self.values.lock().insert(name.to_owned(), value.into());
    }

    fn answer(&self, method: &str, name: &str, extras: Option<&Bundle>) -> Option<Bundle> {
        let (action, table) = method.split_once('_')?;
        let key = format!("{table}/{name}");
        match action {
            "GET" => {
                let value = self.values.lock().get(&key).cloned();
                let value = value.map_or(Variant::Null, Variant::Text);
                Some(Bundle::new().with("value", value))
            }
            "PUT" => {
                let value = extras.and_then(|extras| extras.text("value"));
                match value {
                    Some(value) => self.values.lock().insert(key, value),
                    None => self.values.lock().remove(&key),
                };
                Some(Bundle::new())
            }
            "DELETE" => {
                self.values.lock().remove(&key);
                Some(Bundle::new())
            }
            "LIST" => {
                let prefix = format!("{table}/");
                let values = self.values.lock();
                let of_table = values.iter().filter_map(|(name, value)| {
                    Some(format!("{}={value}", name.strip_prefix(&prefix)?))
                });
                Some(Bundle::new().with("result_settings_list", Variant::Texts(of_table.collect())))
            }
            _ => None,
        }
    }
}

/// Answers for the settings what a content provider answers.
pub(crate) struct SettingsProvider(pub(crate) std::sync::Arc<crate::System>);

impl Object for SettingsProvider {
    fn descriptor(&self) -> &str {
        PROVIDER
    }

    fn stability(&self) -> Stability {
        Stability::System
    }

    fn transact(&self, mut call: Call) -> Result<Writer> {
        let data = &mut call.data;
        data.interface()?;
        let mut answer = Writer::new();
        answer.status(None);
        match call.code {
            CALL => {
                skip_attribution(data)?;
                let _authority = data.optional_string()?;
                let method = data.string()?;
                let name = data.optional_string()?.unwrap_or_default();
                let extras = read_bundle(data)?;
                let result = self.0.settings.answer(&method, &name, extras.as_ref());
                match result {
                    Some(result) => result.write(&mut answer),
                    None => answer.i32(-1),
                }
            }
            GET_TYPE => answer.optional_string(None),
            code => return Err(Error::UnknownTransaction(code)),
        }
        Ok(answer)
    }
}

/// Skips an `AttributionSource`, which stands behind its length.
pub(crate) fn skip_attribution(data: &mut Reader) -> Result<()> {
    data.sized(|_, _| Ok(()))
}

fn read_bundle(data: &mut Reader) -> Result<Option<Bundle>> {
    <rikka_android_types::codecs::Extras as rikka_android_types::Codec>::read(data)
}
