use std::any::Any;
use std::fmt::Debug;
use std::process::Command;
use std::sync::Arc;

use rikka_agent::{Function, ToolKitSet};
use rikka_file_edit::History;
use rikka_prompt::{Facts, Prompt};

use crate::error::Result;

pub trait Machine: Any + Debug + Send + Sync {
    /// The tool that works the machine, unless the agent only gets what runs on it.
    fn tool(&self, prompt: &Prompt, facts: &Facts) -> Result<Option<Function>>;

    /// The tool that closes the apps the agent opened, if the machine has any to open.
    fn closing_tool(&self, _prompt: &Prompt, _facts: &Facts) -> Result<Option<Function>> {
        Ok(None)
    }

    fn toolkit_sets(&self) -> Vec<ToolKitSet> {
        Vec::new()
    }

    /// A machine of its own for another conversation.
    fn isolated(&self) -> Arc<dyn Machine>;

    /// A machine of its own for an agent this conversation starts. The files its programs change
    /// go back with this conversation's.
    fn for_subagent(&self) -> Arc<dyn Machine> {
        self.isolated()
    }

    /// Keeps the files its programs change in `history` as they were, to put them back on a rewind.
    fn keep_files_in(&self, _history: History) {}

    /// Lets a command run on the machine, unless commands stay outside of it.
    fn enter(&self) -> Option<Box<dyn Entry>>;
}

pub trait Entry: Send + Sync {
    fn apply(&self, command: &mut Command);

    fn unavailable(&self) -> Option<&str>;

    fn news(&self) -> Option<String>;
}
