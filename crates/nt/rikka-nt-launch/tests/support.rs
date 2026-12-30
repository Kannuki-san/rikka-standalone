use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use rikka_nt_hive::{Change, Tree, journal};
use rikka_nt_home::{Bases, Installation, Manifest};
use rikka_nt_launch::{Folders, Launcher};
use tempfile::TempDir;

const RUNTIME: &str = "#!/bin/sh
here=${0%/*}
for word in \"$@\"; do echo \"$word\"; done > \"$here/arguments\"
ls \"$here/runs\" > \"$here/runs-then\"
exit 3
";

pub(crate) fn opens(scheme: &str, command: &str) -> [Change; 2] {
    let class = format!("\\REGISTRY\\MACHINE\\SOFTWARE\\Classes\\{scheme}");
    let set = |path: String, name: &str, value: &str| Change::SetValue {
        path,
        name: name.to_owned(),
        kind: 1,
        data: value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect(),
    };
    let command_key = format!("{class}\\shell\\open\\command");
    [
        set(class, "URL Protocol", ""),
        set(command_key, "", command),
    ]
}

pub(crate) struct Place {
    folder: TempDir,
    pub(crate) launcher: Launcher,
}

impl Place {
    pub(crate) fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let at = |name: &str| folder.path().join(name);
        let runtime = at("rikka-nt");
        let launcher = Launcher::at(Folders {
            home: at("windows"),
            bases: vec![at("bases")],
            runs: at("runs"),
            session: at("nt"),
            applications: at("applications"),
            autostart: at("autostart"),
            runtime,
        });
        let manifest = Manifest {
            name: "Windows".to_owned(),
            edition: "Professional".to_owned(),
            language: "ja-JP".to_owned(),
            build: 26100,
            revision: 1,
            bytes: 1,
        };
        let base = manifest.id();
        let bases = Bases::new(at("bases"));
        let system = bases
            .staging(&base)
            .join(Bases::DRIVE)
            .join("Windows/System32");
        let config = system.join("config");
        fs::create_dir_all(&config).expect("folders");
        let software = Tree {
            name: "ROOT".to_owned(),
            ..Tree::default()
        };
        fs::write(config.join("SOFTWARE"), software.to_bytes()).expect("a hive");
        bases.adopt(&base, &manifest).expect("a base");
        let place = Self { folder, launcher };
        place.run_with(RUNTIME);
        place
    }

    pub(crate) fn run_with(&self, script: &str) {
        let runtime = self.path("rikka-nt");
        fs::write(&runtime, script).expect("a script");
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).expect("it runs");
    }

    pub(crate) fn installation(&self) -> Installation {
        let home = self.launcher.home();
        home.begin().expect("drive C: is made");
        let changed = home.update(|config| config.settings.performance_mode = false);
        changed.expect("it changes")
    }

    pub(crate) fn settle(&self, changes: &[Change]) {
        const HEADER: &[u8] = b"RKREG\x01\0\0\x10\0\0\0\0\0\0\0";
        let file = self.launcher.home().drive_folder().join(journal::NAME);
        fs::write(&file, HEADER).expect("a journal");
        journal::append(&file, changes).expect("changes");
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    pub(crate) fn lines(&self, name: &str) -> Vec<String> {
        let text = fs::read_to_string(self.path(name)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    pub(crate) fn names_in(&self, folder: &str) -> Vec<String> {
        let entries = fs::read_dir(self.path(folder))
            .into_iter()
            .flatten()
            .flatten();
        let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }
}
