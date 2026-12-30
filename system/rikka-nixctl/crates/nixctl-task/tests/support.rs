use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use nixctl_task::{Report, Site, Step};

pub(crate) const ACTIVATING: &str = "activating";

const CATALOG: &str = r#"{
  "components": {
    "base": {"name": "Rikka desktop", "summary": "The session", "offer": "required", "version": "0.1.0", "installed": true},
    "browser": {"name": "Browser", "summary": "Browse the web", "offer": "selected", "version": "0.1.0", "installed": true}
  }
}"#;

#[derive(Default)]
pub(crate) struct Heard {
    pub(crate) lines: Vec<String>,
    activating: bool,
}

impl Report for Heard {
    fn step(&mut self, _: Step) {}

    fn output(&mut self, line: &str) {
        self.activating |= line == ACTIVATING;
        self.lines.push(line.to_owned());
    }

    fn is_activating(&self) -> bool {
        self.activating
    }
}

pub(crate) fn script(programs: &Path, name: &str, body: &str) {
    let script = programs.join(name);
    std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("it writes");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("it becomes executable");
}

pub(crate) fn site(folder: &Path, configurations: &str) -> Site {
    let site = Site {
        modules: folder.join("rikka"),
        flake: folder.to_owned(),
        programs: folder.join("bin"),
        catalog: folder.join("catalog.json"),
    };
    std::fs::write(&site.catalog, CATALOG).expect("it writes");
    std::fs::create_dir_all(&site.modules).expect("it makes the modules folder");
    std::fs::create_dir_all(&site.programs).expect("it makes the programs folder");
    script(&site.programs, "nix", &format!("printf '{configurations}'"));
    site
}
