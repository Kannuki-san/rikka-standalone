use std::fs;

use rikka_nt_files::person_name;
use rikka_nt_home::{ProgramOrigin, ProgramTarget};

use crate::support::{Place, link, put, set};

const MENU: &str = "ProgramData/Microsoft/Windows/Start Menu/Programs";

#[test]
fn programs_come_and_go_with_their_shortcuts() {
    let place = Place::new();
    let installation = place.installation();
    let drive = installation.drive_folder();
    put(drive.join("Games"), "Game.exe", b"MZ");
    put(drive.join("Games"), "unins000.exe", b"MZ");
    put(
        drive.join(MENU).join("Maker"),
        "Game.lnk",
        &link("C:\\games\\game.exe"),
    );
    put(
        drive.join(MENU),
        "Remove Game.lnk",
        &link("C:\\Games\\unins000.exe"),
    );
    let home = drive.join("Users").join(person_name());
    let own = home.join("AppData/Roaming/Microsoft/Windows/Start Menu/Programs");
    put(own, "Prompt.lnk", &link("C:\\Windows\\System32\\cmd.exe"));
    let registry = installation.registry().expect("a registry");
    let found = installation.discover(&registry);
    let names: Vec<_> = found.iter().map(|found| found.name.as_str()).collect();
    assert_eq!(names, ["Game"]);
    let game = ProgramTarget::Executable("C:\\Games\\Game.exe".to_owned());
    assert_eq!(found[0].target, game);

    let mut config = installation.config.clone();
    assert_eq!(config.list(&found), ["game"]);
    config.add_program("Added", "Z:\\a.exe".to_owned(), String::new());
    assert!(config.list(&found).is_empty());
    assert!(config.forget_absent(&found).is_empty());

    fs::remove_file(drive.join(MENU).join("Maker/Game.lnk")).expect("it is removed");
    let left = installation.discover(&registry);
    assert_eq!(config.forget_absent(&left), ["game"]);
    let left: Vec<_> = config
        .programs
        .iter()
        .map(|program| program.origin)
        .collect();
    assert_eq!(left, [ProgramOrigin::Added]);
}

#[test]
fn games_of_a_store_are_listed_by_their_addresses() {
    const CLASSES: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes";
    let place = Place::new();
    let installation = place.installation();
    let changes = [
        ("store", "\"C:\\Store\\store.exe\" -- \"%1\""),
        ("gone", "\"C:\\Gone\\gone.exe\" \"%1\""),
        ("https", "\"C:\\Store\\store.exe\" \"%1\""),
    ]
    .map(|(scheme, command)| {
        let path = format!("{CLASSES}\\{scheme}\\shell\\open\\command");
        set(&path, "", command)
    });
    place.settle(&installation, &changes);
    let drive = installation.drive_folder();
    put(drive.join("Store"), "store.exe", b"MZ");
    put(drive.join("Store"), "7.ico", b"icon");
    let shortcut = |address: &str| {
        let icon = "IconIndex=0\r\nIconFile=C:\\Store\\7.ico";
        format!("[InternetShortcut]\r\nURL={address}\r\n{icon}\r\n").into_bytes()
    };
    let desktop = "Users/Public/Desktop";
    for (folder, name, address) in [
        (MENU, "「ゲーム®」.url", "store://run/7"),
        (desktop, "「ゲーム®」.url", "store://run/7"),
        (desktop, "Remove It.URL", "store://run/8"),
        (desktop, "Gone.url", "gone://run/7"),
        (desktop, "Unknown.url", "unknown://run/7"),
        (desktop, "Site.url", "https://store.test/"),
    ] {
        put(drive.join(folder), name, &shortcut(address));
    }

    let registry = installation.registry().expect("a registry");
    let found = installation.discover(&registry);
    let listed: Vec<_> = found
        .iter()
        .map(|found| (found.name.as_str(), found.target.clone()))
        .collect();
    let address = |address: &str| ProgramTarget::Address(address.to_owned());
    let expected = [
        ("「ゲーム®」", address("store://run/7")),
        ("Remove It", address("store://run/8")),
    ];
    assert_eq!(listed, expected);
    for found in &found {
        let (icon, _) = found.icon.as_ref().expect("a picture");
        assert_eq!(*icon, drive.join("Store/7.ico"));
    }

    let followed = place.home.update(|config| {
        config.list(&found);
    });
    let config = followed.expect("it is kept").config;
    assert_eq!(config.programs.len(), 2);
    assert_eq!(place.home.read().expect("it reads").config, config);
}

#[test]
fn lists_of_programs_with_only_files_are_still_read() {
    let place = Place::new();
    let mut expected = place.installation().config;
    expected.add_program("Game", "C:\\Game.exe".to_owned(), "-w".to_owned());
    let stored = fs::read_to_string("tests/data/windows.json").expect("a list");
    let file = place.home.folder().join("windows.json");
    fs::write(&file, &stored).expect("a file");
    let mut read = place.home.read().expect("it reads").config;
    read.base = expected.base.clone();
    assert_eq!(read, expected);

    let foreign = stored.replace("\"id\"", "\"other\": 1, \"id\"");
    fs::write(&file, foreign).expect("a file");
    assert!(place.home.read().is_err());
}
