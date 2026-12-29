use std::path::{Path, PathBuf};
use std::process::Command;

/// A program with tools for agents, and the arguments that choose what it opens as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProgram {
    path: PathBuf,
    arguments: Vec<String>,
    confining: Option<String>,
}

impl AgentProgram {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> AgentProgram {
        AgentProgram {
            path: path.into(),
            arguments: Vec::new(),
            confining: None,
        }
    }

    #[must_use]
    pub fn argument(mut self, argument: impl Into<String>) -> AgentProgram {
        self.arguments.push(argument.into());
        self
    }

    /// Names the argument, put before the others, that makes the program keep to the folder it is
    /// started in. Conversations that may touch nothing else are offered no other programs.
    #[must_use]
    pub fn confined_by(mut self, argument: impl Into<String>) -> AgentProgram {
        self.confining = Some(argument.into());
        self
    }

    /// The program kept to its folder, when it knows how to do that.
    pub(crate) fn confined(&self) -> Option<AgentProgram> {
        let confining = self.confining.clone()?;
        let arguments = std::iter::once(confining).chain(self.arguments.iter().cloned());
        Some(AgentProgram {
            arguments: arguments.collect(),
            ..self.clone()
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn arguments(&self) -> &[String] {
        &self.arguments
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(&self.path);
        command.args(&self.arguments);
        command
    }
}

impl From<PathBuf> for AgentProgram {
    fn from(path: PathBuf) -> AgentProgram {
        AgentProgram::new(path)
    }
}
