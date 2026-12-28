use ade_tools::{ChangeSet, CommandEffect, OutputLog};
use rikka_file_edit::Change;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SideEffect {
    FileChange(Change),
    Command(CommandEffect),
}

impl SideEffect {
    #[must_use]
    pub fn file_change(&self) -> Option<&Change> {
        match self {
            SideEffect::FileChange(change) => Some(change),
            SideEffect::Command(_) => None,
        }
    }

    #[must_use]
    pub fn command_changes(&self) -> Option<&ChangeSet> {
        self.command()
            .map(|command| &command.changes)
            .filter(|changes| !changes.is_empty())
    }

    #[must_use]
    pub fn output_log(&self) -> Option<&OutputLog> {
        self.command()?.log.as_ref()
    }

    pub(crate) fn take_awaited(&mut self) -> Option<u64> {
        match self {
            SideEffect::Command(command) => command.awaited.take(),
            SideEffect::FileChange(_) => None,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.command().is_some_and(CommandEffect::is_empty)
    }

    fn command(&self) -> Option<&CommandEffect> {
        match self {
            SideEffect::Command(command) => Some(command),
            SideEffect::FileChange(_) => None,
        }
    }
}
