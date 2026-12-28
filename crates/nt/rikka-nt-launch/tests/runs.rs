use std::fs;

use rikka_nt_hive::Change;
use rikka_nt_launch::{Error, Invocation};

use crate::support::Place;

const FIRST: [&str; 2] = ["--with-children", "--window"];

#[test]
fn files_run_with_what_opens_them() {
    let place = Place::new();
    let installation = place.installation();
    let system = "C:\\Windows\\System32";
    let powershell = format!("{system}\\WindowsPowerShell\\v1.0\\powershell.exe");
    let shown = |name: &str| installation.drive().windows_path(&place.path(name));
    let cases = [
        ("setup.exe", vec![shown("setup.exe")]),
        (
            "a.msi",
            vec![
                format!("{system}\\msiexec.exe"),
                "/i".to_owned(),
                shown("a.msi"),
            ],
        ),
        (
            "a.BAT",
            vec![
                format!("{system}\\cmd.exe"),
                "/c".to_owned(),
                shown("a.BAT"),
            ],
        ),
        (
            "a.ps1",
            vec![
                powershell,
                "-ExecutionPolicy".to_owned(),
                "Bypass".to_owned(),
                "-File".to_owned(),
                shown("a.ps1"),
            ],
        ),
    ];
    for (name, expected) in cases {
        fs::write(place.path(name), "").expect("a file");
        let invocation = Invocation::File {
            path: place.path(name),
            arguments: vec!["last one".to_owned()],
        };
        let exit = place.launcher.run(&invocation).expect("it runs");
        assert_eq!(exit.code, Some(3));
        let mut words = FIRST.map(str::to_owned).to_vec();
        words.extend(expected);
        words.push("last one".to_owned());
        assert_eq!(place.lines("arguments"), words);
        assert_eq!(place.lines("runs-then").len(), 1);
        assert!(place.launcher.runs().list().is_empty());
    }
    let gone = Invocation::File {
        path: place.path("gone.exe"),
        arguments: Vec::new(),
    };
    assert!(place.launcher.run(&gone).is_err());
}

#[test]
fn the_desktop_shows_what_is_listed() {
    let place = Place::new();
    place.installation();
    let home = place.launcher.home();
    let added = home.update(|config| {
        config.add_program("My Game", "C:\\Game\\Game.exe".to_owned(), String::new());
        config.startup.push("Helper".to_owned());
    });
    added.expect("a program");
    place.launcher.refresh().expect("it shows");
    let own = "rikka-windows-my-game.desktop";
    assert_eq!(place.names_in("applications"), [own]);
    let lines = place.lines(&format!("applications/{own}"));
    let command = "Exec=rikka windows run --program my-game";
    assert!(lines.iter().any(|line| line == command), "{lines:?}");
    assert_eq!(place.names_in("autostart"), ["rikka-windows.desktop"]);

    let hide = home.update(|config| {
        config.programs[0].is_in_launcher = false;
        config.startup.clear();
    });
    hide.expect("it changes");
    place.launcher.refresh().expect("it shows");
    assert!(place.names_in("applications").is_empty());
    assert!(place.names_in("autostart").is_empty());
}

#[test]
fn addresses_reach_the_program_that_opens_them() {
    const CLASS: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes\\game";
    let place = Place::new();
    let drive = place.installation().drive_folder();
    let set = |path: &str, name: &str, value: &str| Change::SetValue {
        path: path.to_owned(),
        name: name.to_owned(),
        kind: 1,
        data: value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect(),
    };
    let command = "\"C:\\Game.exe\" --open=\"%1\"";
    place.settle(&[
        set(CLASS, "URL Protocol", ""),
        set(&format!("{CLASS}\\shell\\open\\command"), "", command),
    ]);
    fs::write(drive.join("Game.exe"), "MZ").expect("a program");

    place.launcher.refresh().expect("it shows");
    let lines = place.lines("applications/rikka-windows.links.desktop");
    for line in [
        "Exec=rikka windows run --link %u",
        "MimeType=x-scheme-handler/game;",
        "NoDisplay=true",
    ] {
        assert!(lines.iter().any(|known| known == line), "{lines:?}");
    }

    let address = "game://sign-in/secret";
    let opened = place.launcher.run(&Invocation::Link(address.to_owned()));
    opened.expect("it runs");
    let expected = [
        FIRST[0],
        FIRST[1],
        "C:\\Game.exe",
        &format!("--open={address}"),
    ];
    assert_eq!(place.lines("arguments"), expected);
    let logs = place.launcher.home().read().expect("it is there").logs();
    for log in fs::read_dir(logs).expect("logs").flatten() {
        let text = fs::read_to_string(log.path()).expect("a log");
        assert!(!text.contains("secret"), "{text}");
    }
    let unknown = place
        .launcher
        .run(&Invocation::Link("other://x".to_owned()));
    assert!(matches!(unknown, Err(Error::NoOpener(scheme)) if scheme == "other"));
}

#[test]
fn preparing_tells_when_windows_does_not_start() {
    let place = Place::new();
    place.installation();
    let failed = place.launcher.run(&Invocation::Prepare);
    assert!(matches!(failed, Err(Error::Preparation)), "{failed:?}");
    let installation = place.launcher.home().read().expect("it is there");
    assert!(!installation.config.is_ready);
}

#[test]
fn runs_nobody_watches_over_are_forgotten() {
    let place = Place::new();
    fs::create_dir_all(place.path("runs")).expect("a folder");
    fs::write(place.path("runs/12.json"), "{}").expect("a file");
    assert!(place.launcher.runs().list().is_empty());
    assert!(place.names_in("runs").is_empty());
}

#[test]
fn files_are_known_until_they_change() {
    let place = Place::new();
    let drive = place.installation().drive_folder();
    let file = place.path("setup.exe");
    fs::write(&file, "one").expect("a file");
    let launcher = &place.launcher;
    assert!(!launcher.knows(&file));
    launcher.remember(&file).expect("it is remembered");
    assert!(launcher.knows(&file));
    fs::write(&file, "another").expect("another file");
    assert!(!launcher.knows(&file));
    let installed = drive.join("Tool.exe");
    fs::write(&installed, "MZ").expect("a program");
    assert!(launcher.knows(&installed));
    assert!(!launcher.knows(&place.path("gone.exe")));
}
