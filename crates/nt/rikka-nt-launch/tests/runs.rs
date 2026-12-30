use std::fs;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rikka_nt_launch::{Error, Invocation};
use rikka_xdg::Watch;

use crate::support::{Place, opens};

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
    let place = Place::new();
    let drive = place.installation().drive_folder();
    place.settle(&opens("game", "\"C:\\Game.exe\" --open=\"%1\""));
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
fn games_of_a_store_show_while_it_runs_and_start_through_it() {
    const PATIENCE: Duration = Duration::from_secs(30);
    const STORE: &str = "#!/bin/sh
here=${0%/*}
desktop=\"$here/windows/drive_c/Users/Public/Desktop\"
shortcut() { printf '[InternetShortcut]\\r\\nURL=store://run/7\\r\\n' > \"$desktop/Game.url\"; }
proceed() { read -r _ < \"$here/proceed\"; }
mkdir -p \"$desktop\"
shortcut
proceed
rm \"$desktop/Game.url\"
proceed
shortcut
proceed
";
    let place = Place::new();
    let drive = place.installation().drive_folder();
    place.settle(&opens("store", "\"C:\\Store.exe\" -- \"%1\""));
    fs::write(drive.join("Store.exe"), "MZ").expect("a program");
    let script = fs::read_to_string(place.path("rikka-nt")).expect("a script");
    place.run_with(STORE);
    let applications = place.path("applications");
    fs::create_dir_all(&applications).expect("a folder");
    let (changed, changes) = mpsc::channel();
    let _watch = Watch::folder(&applications, move || {
        let _ = changed.send(());
    })
    .expect("it is watched");

    let made = Command::new("mkfifo").arg(place.path("proceed")).status();
    assert!(made.expect("mkfifo runs").success());
    let proceed = || fs::write(place.path("proceed"), "").expect("the store goes on");

    let own = "rikka-windows-game.desktop";
    let await_shown = |is_shown: bool| {
        while applications.join(own).exists() != is_shown {
            changes.recv_timeout(PATIENCE).expect("the desktop follows");
        }
    };
    thread::scope(|scope| {
        let store = scope.spawn(|| {
            let store = Invocation::Command("C:\\Store.exe".to_owned());
            place.launcher.run(&store)
        });
        await_shown(true);
        let home = place.launcher.home();
        let chosen = home.update(|config| config.programs[0].name = "Mine".to_owned());
        chosen.expect("it is kept");
        proceed();
        await_shown(false);
        proceed();
        await_shown(true);
        assert!(!store.is_finished());
        proceed();
        store.join().expect("no panic").expect("it ran");
    });
    let lines = place.lines(&format!("applications/{own}"));
    for line in ["Name=Mine", "Exec=rikka windows run --program game"] {
        assert!(lines.iter().any(|known| known == line), "{lines:?}");
    }

    place.run_with(&script);
    let game = Invocation::Program {
        id: "game".to_owned(),
        arguments: Vec::new(),
    };
    place.launcher.run(&game).expect("it starts");
    let expected = [FIRST[0], FIRST[1], "C:\\Store.exe", "--", "store://run/7"];
    assert_eq!(place.lines("arguments"), expected);

    fs::remove_file(drive.join("Users/Public/Desktop/Game.url")).expect("it is removed");
    place.launcher.refresh().expect("it shows");
    assert!(!applications.join(own).exists());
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
