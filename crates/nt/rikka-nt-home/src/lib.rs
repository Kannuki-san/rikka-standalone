//! The Windows of a person: an installed one that all people of the machine
//! share, over it what is different in theirs, what the person chose, and which
//! programs there are.

mod associations;
mod bases;
mod command;
mod config;
mod drive;
mod error;
mod home;
mod installation;
mod language;
mod programs;
mod registry;
mod software;
mod startup;

pub use associations::Association;
pub use bases::{Base, Bases, Manifest};
pub use command::{split_arguments, split_command};
pub use config::{
    Config, OlderWindows, Program, ProgramOrigin, ProgramSettings, ProgramTarget, Settings,
    Variable,
};
pub use drive::Drive;
pub use error::{Error, Result};
pub use home::{Home, session_folder};
pub use installation::Installation;
pub use language::Language;
pub use programs::{Discovered, is_shortcut, program_maker, program_name};
pub use registry::{Registry, Value};
pub use rikka_nt_program::IconChoice;
pub use software::Software;
pub use startup::StartupItem;
