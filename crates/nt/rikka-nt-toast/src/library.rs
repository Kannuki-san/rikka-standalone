use rikka_nt_com::HResult;
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Library, LibraryFunction, RegistryRoot, RegistryValue, ValueData,
};

use crate::manager;

const NAME: &str = "rikkatoast.dll";
const CLASSES: [&str; 2] = ["ToastNotificationManager", "ToastNotification"];

/// What programs load for notifications.
#[must_use]
pub fn toast_library() -> Library {
    let functions = function_table! {
        DllCanUnloadNow => stays,
        DllGetActivationFactory => manager::factory,
    };
    let exports = functions
        .iter()
        .zip(1..)
        .map(|(function, ordinal)| LibraryFunction {
            name: Some(function.name),
            ordinal,
            function: *function,
        });
    Library {
        name: NAME,
        exports: exports.collect(),
        imports: Vec::new(),
        version: None,
    }
}

fn stays() -> u32 {
    HResult::FALSE.0
}

/// Names the library as where these classes are, for programs of both widths.
#[must_use]
pub fn toast_values() -> Vec<RegistryValue> {
    const PLACES: [&str; 2] = ["SOFTWARE", "SOFTWARE\\WOW6432Node"];
    let mut values = Vec::new();
    for place in PLACES {
        for class in CLASSES {
            values.push(RegistryValue {
                root: RegistryRoot::Machine,
                key: format!(
                    "{place}\\Microsoft\\WindowsRuntime\\ActivatableClassId\\Windows.UI.Notifications.{class}"
                ),
                name: "DllPath",
                data: ValueData::Text(format!("C:\\Windows\\System32\\{NAME}")),
            });
        }
    }
    values
}
