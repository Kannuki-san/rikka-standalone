use std::collections::HashSet;

use rikka_nt_home::{Installation, Software, StartupItem};
use rikka_nt_launch::{Component, Host, Launcher, RunRecord, WindowsProcess};

pub(super) struct Reading {
    pub(super) installation: Installation,
    pub(super) pictured: HashSet<String>,
    pub(super) software: Vec<Software>,
    pub(super) components: HashSet<&'static str>,
    pub(super) startup: Vec<StartupItem>,
    pub(super) runs: Vec<RunRecord>,
    pub(super) processes: Vec<WindowsProcess>,
    pub(super) host: Host,
}

impl Reading {
    pub(super) fn take(launcher: &Launcher) -> rikka_nt_launch::Result<Self> {
        let installation = launcher.home().read()?;
        let registry = installation
            .registry()
            .inspect_err(|error| tracing::warn!(%error, "failed to read registry"))
            .ok();
        let software = registry
            .as_ref()
            .map(|registry| registry.software())
            .unwrap_or_default();
        let startup = registry.map(|registry| installation.startup_items(&registry));
        let drive = installation.drive();
        let programs = installation.config.programs.iter();
        Ok(Self {
            pictured: programs
                .filter(|program| installation.icon(&program.id).is_file())
                .map(|program| program.id.clone())
                .collect(),
            components: Component::all()
                .iter()
                .filter(|component| component.is_installed(&drive, &software))
                .map(|component| component.id)
                .collect(),
            software,
            startup: startup.unwrap_or_default(),
            runs: launcher.runs().list(),
            processes: launcher.processes(),
            host: Host::probe(),
            installation,
        })
    }

    pub(super) fn is_ready(&self) -> bool {
        self.installation.base.is_some() && self.installation.config.is_ready
    }
}
