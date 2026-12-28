use std::io::{self, Write};

use rikka_android_home::{Home, Release};
use rikka_android_session::{App, Permission, Session};
use serde::Serialize;

use crate::listed::Listed;
use crate::printer::Report;

#[derive(Serialize)]
pub(super) struct Standing {
    is_installed: bool,
    is_running: bool,
    release: String,
}

impl Standing {
    pub(super) fn of(home: &Home, session: &Session) -> Self {
        let release = Release::pinned();
        Self {
            is_installed: home.system(&release).is_some(),
            is_running: session.is_running(),
            release: release.name,
        }
    }
}

impl Report for Standing {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let state = match (self.is_installed, self.is_running) {
            (false, _) => "not installed",
            (true, true) => "running",
            (true, false) => "ready",
        };
        writeln!(out, "State:    {state}")?;
        writeln!(out, "Release:  {}", self.release)
    }
}

pub(super) fn apps(apps: Vec<App>) -> Listed<App, 4> {
    Listed {
        header: ["APP", "NAME", "VERSION", "STATE"],
        items: apps,
        cells: |app| {
            let state = if app.is_running { "running" } else { "" };
            [
                app.package.clone(),
                app.label.clone(),
                app.version.clone().unwrap_or_default(),
                state.to_owned(),
            ]
        },
    }
}

pub(super) fn permissions(permissions: Vec<Permission>) -> Listed<Permission, 3> {
    Listed {
        header: ["PERMISSION", "NAME", "STATE"],
        items: permissions,
        cells: |permission| {
            let state = if permission.is_granted {
                "allowed"
            } else {
                ""
            };
            [
                permission.name.clone(),
                permission.label.clone(),
                state.to_owned(),
            ]
        },
    }
}
