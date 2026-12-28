use rikka_nt_hive::Change;
use rikka_nt_home::{Association, StartupItem, Value};

use crate::support::{PERSON, Place, set};

const VERSION: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion";

#[test]
fn changes_lie_over_the_installed_registry() {
    let place = Place::new();
    let installation = place.installation();
    let edge = format!("{VERSION}\\Uninstall\\Edge");
    place.settle(
        &installation,
        &[
            set(VERSION, "Name", "changed"),
            Change::DeleteKey { path: edge.clone() },
            set(&format!("{VERSION}\\Uninstall\\Own"), "DisplayName", "Own"),
            Change::DeleteValue {
                path: format!("{VERSION}\\Run"),
                name: "security".to_owned(),
            },
        ],
    );
    let registry = installation.registry().expect("the registry");
    assert_eq!(registry.text(VERSION, "name").as_deref(), Some("changed"));
    assert_eq!(registry.subkeys(&format!("{VERSION}\\Uninstall")), ["Own"]);
    assert_eq!(registry.value(&edge, "DisplayName"), None);
    assert!(registry.values(&format!("{VERSION}\\Run")).is_empty());
    assert_eq!(registry.subkeys(VERSION), ["Run", "Uninstall"]);
}

#[test]
fn installed_software_is_listed() {
    let place = Place::new();
    let installation = place.installation();
    let key = |id: &str| format!("{VERSION}\\Uninstall\\{id}");
    let person = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    place.settle(
        &installation,
        &[
            set(&key("Tool"), "DisplayName", "Tool"),
            set(&key("Tool"), "DisplayVersion", "2.0"),
            set(
                &key("Tool"),
                "UninstallString",
                "\"C:\\Tool\\unins000.exe\"",
            ),
            set(&key("{1}"), "DisplayName", "Package"),
            Change::SetValue {
                path: key("{1}"),
                name: "WindowsInstaller".to_owned(),
                kind: 4,
                data: 1_u32.to_le_bytes().to_vec(),
            },
            set(&key("Part"), "DisplayName", "Part"),
            set(&key("Part"), "ParentKeyName", "Tool"),
            set(
                &format!("\\REGISTRY\\USER\\{PERSON}\\{person}\\Mine"),
                "DisplayName",
                "Mine",
            ),
            set(
                &format!("\\REGISTRY\\USER\\{PERSON}\\{person}\\Mine"),
                "UninstallString",
                "a",
            ),
        ],
    );
    let registry = installation.registry().expect("the registry");
    let software = registry.software();
    let known: Vec<_> = software
        .iter()
        .map(|known| (known.name.as_str(), known.uninstaller.as_str()))
        .collect();
    assert_eq!(
        known,
        [
            ("Mine", "a"),
            ("Package", "msiexec.exe /x {1}"),
            ("Tool", "\"C:\\Tool\\unins000.exe\""),
        ]
    );
    let number = registry.value(&key("{1}"), "WindowsInstaller");
    assert_eq!(number, Some(Value::Number(1)));
}

#[test]
fn only_what_programs_added_starts_at_logon() {
    let place = Place::new();
    let installation = place.installation();
    place.settle(
        &installation,
        &[set(&format!("{VERSION}\\Run"), "Tool", "tool.exe /tray")],
    );
    let registry = installation.registry().expect("the registry");
    let tool = StartupItem {
        name: "Tool".to_owned(),
        command: "tool.exe /tray".to_owned(),
    };
    assert_eq!(installation.startup_items(&registry), [tool]);
}

#[test]
fn programs_tell_which_addresses_they_open() {
    const CLASSES: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes";
    let place = Place::new();
    let installation = place.installation();
    let of_class = |class: &str, command: &str| {
        let key = format!("{CLASSES}\\{class}");
        let command_key = format!("{key}\\shell\\open\\command");
        [
            set(&key, "URL Protocol", ""),
            set(&command_key, "", command),
        ]
    };
    let mut changes = Vec::new();
    changes.extend(of_class(
        "Game",
        "\"C:\\My Game\\game.exe\" --quiet --open=\"%1\"",
    ));
    changes.extend(of_class("https", "browser.exe %1"));
    changes.extend(of_class("bad;name", "bad.exe %1"));
    changes.push(set(&format!("{CLASSES}\\idle"), "URL Protocol", ""));
    place.settle(&installation, &changes);
    let registry = installation.registry().expect("the registry");
    assert_eq!(registry.schemes(), ["game"]);
    let address = "game://sign-in/\" --other \"";
    let opener = registry.opener(address).expect("a program");
    assert_eq!(opener.0, "C:\\My Game\\game.exe");
    assert_eq!(
        opener.1,
        ["--quiet".to_owned(), format!("--open={address}")]
    );
    assert_eq!(registry.opener("idle://x"), None);
    assert_eq!(registry.opener("no address"), None);
}

#[test]
fn programs_tell_which_files_they_open() {
    const CLASSES: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes";
    let place = Place::new();
    let installation = place.installation();
    let command = format!("{CLASSES}\\Tool.File\\shell\\open\\command");
    place.settle(
        &installation,
        &[
            set(&format!("{CLASSES}\\.TLF"), "", "Tool.File"),
            set(&format!("{CLASSES}\\.none"), "", "Missing"),
            set(&command, "", "\"C:\\Tool\\tool.exe\" \"%1\""),
        ],
    );
    let registry = installation.registry().expect("the registry");
    let association = Association {
        extension: "tlf".to_owned(),
        executable: "C:\\Tool\\tool.exe".to_owned(),
    };
    assert_eq!(registry.associations(), [association]);
}
