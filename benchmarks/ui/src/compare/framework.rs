use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use super::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framework {
    Rikka,
    Gpui,
    GpuiFast,
    Bui,
    BuiGpu,
    Egui,
    Iced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    Wayland,
    X11,
}

impl Framework {
    pub const ALL: [Framework; 7] = [
        Framework::Rikka,
        Framework::Gpui,
        Framework::GpuiFast,
        Framework::Bui,
        Framework::BuiGpu,
        Framework::Egui,
        Framework::Iced,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Framework::Rikka => "rikka",
            Framework::Gpui => "gpui",
            Framework::GpuiFast => "gpui-fast",
            Framework::Bui => "bui",
            Framework::BuiGpu => "bui-gpu",
            Framework::Egui => "egui",
            Framework::Iced => "iced",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Framework> {
        Framework::ALL
            .into_iter()
            .find(|framework| framework.name() == name)
    }

    #[must_use]
    pub(crate) fn display(self) -> Display {
        match self {
            Framework::BuiGpu => Display::X11,
            _ => Display::Wayland,
        }
    }

    pub fn program(self) -> Result<PathBuf, Error> {
        beside(self.program_name())
    }

    #[must_use]
    pub fn environment(self) -> Vec<(&'static str, OsString)> {
        match self {
            Framework::Bui => vec![("BUI_GPU", "0".into())],
            Framework::BuiGpu => vec![("BUI_GPU", "1".into())],
            _ => Vec::new(),
        }
    }

    fn program_name(self) -> &'static str {
        match self {
            Framework::Rikka => "ui-app-rikka",
            Framework::Gpui => "ui-app-gpui",
            Framework::GpuiFast => "ui-app-gpui-fast",
            Framework::Bui | Framework::BuiGpu => "ui-app-bui",
            Framework::Egui => "ui-app-egui",
            Framework::Iced => "ui-app-iced",
        }
    }
}

pub(crate) fn beside(program: &str) -> Result<PathBuf, Error> {
    let own = std::env::current_exe().map_err(Error::Unplaced)?;
    Ok(own.with_file_name(program))
}

impl fmt::Display for Framework {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}
