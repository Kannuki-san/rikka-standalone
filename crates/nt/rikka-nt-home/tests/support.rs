use std::fs;
use std::path::PathBuf;

use rikka_nt_files::person_name;
use rikka_nt_hive::journal::{self, Change};
use rikka_nt_hive::{Tree, TreeValue};
use rikka_nt_home::{Bases, Home, Installation, Manifest};
use tempfile::TempDir;

pub(crate) const PERSON: &str = "S-1-5-21-1-2-3-1000";

pub(crate) struct Place {
    _folder: TempDir,
    pub(crate) home: Home,
}

pub(crate) fn text(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

fn key(name: &str, values: &[(&str, &str)], subkeys: Vec<Tree>) -> Tree {
    let values = values.iter().map(|(name, value)| TreeValue {
        name: (*name).to_owned(),
        kind: 1,
        data: text(value),
    });
    Tree {
        name: name.to_owned(),
        values: values.collect(),
        subkeys,
        ..Tree::default()
    }
}

fn software() -> Tree {
    let edge = key("Edge", &[("DisplayName", "Edge")], Vec::new());
    let uninstall = key("Uninstall", &[], vec![edge]);
    let run = key("Run", &[("Security", "security.exe")], Vec::new());
    let version = key("CurrentVersion", &[], vec![run, uninstall]);
    let windows = key("Windows", &[], vec![version]);
    key("ROOT", &[], vec![key("Microsoft", &[], vec![windows])])
}

impl Place {
    pub(crate) fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let bases = Bases::new(folder.path().join("bases"));
        let home = Home::new(folder.path().join("home"), [bases.clone()]);
        let manifest = Manifest {
            name: "Windows".to_owned(),
            edition: "Professional".to_owned(),
            language: "ja-JP".to_owned(),
            build: 26100,
            revision: 1,
            bytes: 1,
        };
        let id = manifest.id();
        let drive = bases.staging(&id).join(Bases::DRIVE);
        let config = drive.join("Windows/System32/config");
        fs::create_dir_all(&config).expect("folders");
        fs::create_dir_all(drive.join("Program Files")).expect("folders");
        fs::write(config.join("SOFTWARE"), software().to_bytes()).expect("a hive");
        fs::write(drive.join("Windows/System32/cmd.exe"), "MZ").expect("a program");
        let links = "Users/Default/AppData/Roaming/Microsoft/Windows/Start Menu/Programs";
        fs::create_dir_all(drive.join(links)).expect("folders");
        fs::write(
            drive.join(links).join("Prompt.lnk"),
            link("C:\\Windows\\System32\\cmd.exe"),
        )
        .expect("a shortcut");
        bases.adopt(&id, &manifest).expect("a base");
        Self {
            _folder: folder,
            home,
        }
    }

    pub(crate) fn installation(&self) -> Installation {
        self.home.begin().expect("drive C: is made")
    }

    pub(crate) fn settle(&self, installation: &Installation, changes: &[Change]) {
        const HEADER: &[u8] = b"RKREG\x01\0\0\x10\0\0\0\0\0\0\0";
        let drive = installation.drive_folder();
        fs::write(drive.join("person.sid"), PERSON).expect("an account");
        fs::write(drive.join(journal::NAME), HEADER).expect("a journal");
        fs::create_dir_all(drive.join("Users").join(person_name())).expect("a folder");
        journal::append(&drive.join(journal::NAME), changes).expect("changes");
    }
}

pub(crate) fn set(path: &str, name: &str, value: &str) -> Change {
    Change::SetValue {
        path: path.to_owned(),
        name: name.to_owned(),
        kind: 1,
        data: text(value),
    }
}

pub(crate) fn link(target: &str) -> Vec<u8> {
    const CLASS: [u8; 16] = [
        0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46,
    ];
    const HAS_LINK_INFO: u32 = 0x2;
    const HAS_LOCAL_PATH: u32 = 0x1;
    const INFO_LEN: u32 = 0x1c;
    let mut bytes = 0x4c_u32.to_le_bytes().to_vec();
    bytes.extend(CLASS);
    bytes.extend(HAS_LINK_INFO.to_le_bytes());
    bytes.resize(0x4c, 0);
    let end = INFO_LEN + target.len() as u32;
    for field in [end + 2, INFO_LEN, HAS_LOCAL_PATH, 0, INFO_LEN, 0, end] {
        bytes.extend(field.to_le_bytes());
    }
    bytes.extend(target.as_bytes());
    bytes.extend([0, 0]);
    bytes
}

pub(crate) fn put(folder: PathBuf, name: &str, contents: &[u8]) {
    fs::create_dir_all(&folder).expect("folders");
    fs::write(folder.join(name), contents).expect("a file");
}
