use std::io::{self, Write};

use rikka_format::{format_duration, format_timestamp};
use rikka_nt_home::{Drive, Installation, Program, ProgramTarget, Software};
use rikka_nt_launch::{Component, WindowsProcess};
use serde::Serialize;

use crate::listed::Listed;
use crate::printer::Report;

#[derive(Serialize)]
pub(super) struct Standing {
    is_installed: bool,
    is_ready: bool,
    is_running: bool,
    name: Option<String>,
    version: Option<String>,
    language: Option<String>,
}

impl Standing {
    pub(super) fn of(installation: &Installation) -> Self {
        let manifest = installation.base.as_ref().map(|base| &base.manifest);
        Self {
            is_installed: manifest.is_some(),
            is_ready: installation.config.is_ready,
            is_running: installation.is_running(),
            name: manifest.map(|manifest| manifest.name.clone()),
            version: manifest.map(|known| format!("{}.{}", known.build, known.revision)),
            language: manifest.map(|manifest| manifest.language.clone()),
        }
    }
}

impl Report for Standing {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let state = match self {
            Self {
                is_installed: false,
                ..
            } => "not installed",
            Self {
                is_running: true, ..
            } => "running",
            Self { is_ready: true, .. } => "ready",
            _ => "not started yet",
        };
        writeln!(out, "State:     {state}")?;
        let known = [
            ("Windows:  ", &self.name),
            ("Version:  ", &self.version),
            ("Language: ", &self.language),
        ];
        for (label, value) in known {
            if let Some(value) = value {
                writeln!(out, "{label} {value}")?;
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub(super) struct ProgramRow {
    id: String,
    name: String,
    #[serde(flatten)]
    target: ProgramTarget,
    play_seconds: u64,
    last_played: Option<i64>,
}

pub(super) fn programs(programs: Vec<Program>) -> Listed<ProgramRow, 5> {
    let row = |program: Program| ProgramRow {
        id: program.id,
        name: program.name,
        target: program.target,
        play_seconds: program.play_seconds,
        last_played: program.last_played,
    };
    Listed {
        header: ["ID", "NAME", "PROGRAM", "USED", "LAST USED"],
        items: programs.into_iter().map(row).collect(),
        cells: |row| {
            [
                row.id.clone(),
                row.name.clone(),
                row.target.as_str().to_owned(),
                format_duration(std::time::Duration::from_secs(row.play_seconds)),
                row.last_played.map(format_timestamp).unwrap_or_default(),
            ]
        },
    }
}

#[derive(Serialize)]
pub(super) struct ProcessRow {
    id: u32,
    name: String,
    is_of_system: bool,
}

pub(super) fn processes(processes: Vec<WindowsProcess>) -> Listed<ProcessRow, 3> {
    let row = |process: WindowsProcess| ProcessRow {
        id: process.id,
        name: process.name,
        is_of_system: process.is_of_system,
    };
    Listed {
        header: ["PID", "PROGRAM", "KIND"],
        items: processes.into_iter().map(row).collect(),
        cells: |row| {
            let kind = if row.is_of_system {
                "system"
            } else {
                "program"
            };
            [row.id.to_string(), row.name.clone(), kind.to_owned()]
        },
    }
}

#[derive(Serialize)]
pub(super) struct SoftwareRow {
    id: String,
    name: String,
    version: Option<String>,
    publisher: Option<String>,
}

pub(super) fn software(software: Vec<Software>) -> Listed<SoftwareRow, 4> {
    let row = |software: Software| SoftwareRow {
        id: software.id,
        name: software.name,
        version: software.version,
        publisher: software.publisher,
    };
    Listed {
        header: ["ID", "NAME", "VERSION", "PUBLISHER"],
        items: software.into_iter().map(row).collect(),
        cells: |row| {
            [
                row.id.clone(),
                row.name.clone(),
                row.version.clone().unwrap_or_default(),
                row.publisher.clone().unwrap_or_default(),
            ]
        },
    }
}

#[derive(Serialize)]
pub(super) struct ComponentRow {
    id: &'static str,
    name: &'static str,
    is_installed: bool,
}

pub(super) fn components(drive: &Drive, software: &[Software]) -> Listed<ComponentRow, 3> {
    let row = |component: &Component| ComponentRow {
        id: component.id,
        name: component.name,
        is_installed: component.is_installed(drive, software),
    };
    Listed {
        header: ["ID", "NAME", "STATE"],
        items: Component::all().iter().map(row).collect(),
        cells: |row| {
            let state = if row.is_installed { "installed" } else { "" };
            [row.id.to_owned(), row.name.to_owned(), state.to_owned()]
        },
    }
}
