//! The browser and mail program of the desktop as those of Windows.
//!
//! Windows programs open an address by running the command the registry has for
//! its scheme. For web and mail addresses that command hands them to the
//! desktop.

use std::process::Command;

use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Library, LibraryFunction, RegistryRoot, RegistryValue, User, ValueData,
};
use rikka_nt_shared::Private;
use rikka_open::Link;

const NAME: &str = "rikkalinks.dll";
const SCHEMES: [&str; 3] = ["http", "https", "mailto"];
const LAUNCHER: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsSystemLauncherTestHooks";
const COMMAND: &str = "rikka";
const OPEN: [&str; 2] = ["windows", "open"];

/// What the command for web and mail addresses loads.
#[must_use]
pub fn links_library() -> Library {
    let functions = function_table! {
        OpenAddressW => open_address,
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

/// Names the library as what opens web and mail addresses.
///
/// The shell of Windows asks a process of its own which program opens a web
/// address, and fails without it; the value `EnableAppUriUserDefaults` has it look into
/// the registry itself.
#[must_use]
pub fn links_values() -> Vec<RegistryValue> {
    let command =
        format!("C:\\Windows\\System32\\rundll32.exe C:\\Windows\\System32\\{NAME},OpenAddress %1");
    let value = |key: String, name: &'static str, data: ValueData| RegistryValue {
        root: RegistryRoot::Machine,
        key,
        name,
        data,
    };
    let looks_itself = value(
        LAUNCHER.to_owned(),
        "EnableAppUriUserDefaults",
        ValueData::Number(1),
    );
    SCHEMES
        .iter()
        .flat_map(|scheme| {
            let class = format!("SOFTWARE\\Classes\\{scheme}");
            [
                value(
                    format!("{class}\\shell\\open\\command"),
                    "",
                    ValueData::Text(command.clone()),
                ),
                value(class, "URL Protocol", ValueData::Text(String::new())),
            ]
        })
        .chain([looks_itself])
        .collect()
}

fn open_address(_window: u64, _module: u64, address: User<u16>, _shown: u32) -> u32 {
    let address = match address.read_text() {
        Ok(address) => address,
        Err(status) => {
            tracing::warn!(%status, "unreadable address");
            return 0;
        }
    };
    let _private = Private::enter();
    let opened = Link::parse(&address).and_then(|link| {
        let mut command = Command::new(rikka_open::companion(COMMAND));
        command.args(OPEN).arg(link.as_str());
        rikka_open::spawn_detached(&mut command)
    });
    if let Err(error) = opened {
        tracing::warn!(%error, "failed to open address");
    }
    0
}
