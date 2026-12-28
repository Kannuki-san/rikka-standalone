use std::fs;

use rikka_nt_files::person_name;
use rikka_nt_home::ProgramOrigin;

use crate::support::{Place, link, put};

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
    let found = installation.discover();
    let names: Vec<_> = found.iter().map(|found| found.name.as_str()).collect();
    assert_eq!(names, ["Game"]);
    assert_eq!(found[0].executable, "C:\\Games\\Game.exe");

    let mut config = installation.config.clone();
    let (added, forgotten) = config.follow(&found);
    assert_eq!((added.len(), forgotten.len()), (1, 0));
    config.add_program("Added", "Z:\\a.exe".to_owned(), String::new());
    assert_eq!(config.follow(&found), (Vec::new(), Vec::new()));

    fs::remove_file(drive.join(MENU).join("Maker/Game.lnk")).expect("it is removed");
    let (_, forgotten) = config.follow(&installation.discover());
    assert_eq!(forgotten, ["game"]);
    let left: Vec<_> = config
        .programs
        .iter()
        .map(|program| program.origin)
        .collect();
    assert_eq!(left, [ProgramOrigin::Added]);
}
