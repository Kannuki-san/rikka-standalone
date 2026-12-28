use std::path::PathBuf;

use crate::components::Component;

/// A program that comes with Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    CommandPrompt,
    PowerShell,
    RegistryEditor,
    TaskManager,
    ControlPanel,
    Notepad,
    SystemInformation,
}

impl Tool {
    pub const ALL: [Self; 7] = [
        Self::CommandPrompt,
        Self::PowerShell,
        Self::RegistryEditor,
        Self::TaskManager,
        Self::ControlPanel,
        Self::Notepad,
        Self::SystemInformation,
    ];

    /// What commands call it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::CommandPrompt => "command-prompt",
            Self::PowerShell => "powershell",
            Self::RegistryEditor => "registry-editor",
            Self::TaskManager => "task-manager",
            Self::ControlPanel => "control-panel",
            Self::Notepad => "notepad",
            Self::SystemInformation => "system-information",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    pub(crate) fn program(self) -> &'static str {
        match self {
            Self::CommandPrompt => "C:\\Windows\\System32\\cmd.exe",
            Self::PowerShell => "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            Self::RegistryEditor => "C:\\Windows\\regedit.exe",
            Self::TaskManager => "C:\\Windows\\System32\\Taskmgr.exe",
            Self::ControlPanel => "C:\\Windows\\System32\\control.exe",
            Self::Notepad => "C:\\Windows\\System32\\notepad.exe",
            Self::SystemInformation => "C:\\Windows\\System32\\msinfo32.exe",
        }
    }
}

/// What to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invocation {
    /// A program it lists, with more arguments.
    Program {
        id: String,
        arguments: Vec<String>,
    },
    /// A file of the desktop: a program, an installer, a shortcut or a script.
    File {
        path: PathBuf,
        arguments: Vec<String>,
    },
    /// A command as Windows has them, such as that of an uninstaller.
    Command(String),
    /// An address a program said it opens, such as the one a browser returns to
    /// after signing in.
    Link(String),
    Tool(Tool),
    /// Installs what programs count on but do not bring along.
    Component(&'static Component),
    /// What starts with the session.
    Startup,
    /// Nothing but what the first run does.
    Prepare,
}

const PROGRAM: &str = "--program";
const FILE: &str = "--file";
const COMMAND: &str = "--command";
pub(crate) const LINK: &str = "--link";
const TOOL: &str = "--tool";
const COMPONENT: &str = "--component";
const STARTUP: &str = "--startup";
const PREPARE: &str = "--prepare";

impl Invocation {
    /// The arguments that stand for it.
    #[must_use]
    pub fn to_arguments(&self) -> Vec<String> {
        let words = |flag: &str, words: &[&str]| -> Vec<String> {
            let words = [flag].into_iter().chain(words.iter().copied());
            words.map(str::to_owned).collect()
        };
        match self {
            Self::Program { id, arguments } => {
                let mut words = words(PROGRAM, &[id]);
                words.extend(arguments.iter().cloned());
                words
            }
            Self::File { path, arguments } => {
                let mut words = words(FILE, &[&path.to_string_lossy()]);
                words.extend(arguments.iter().cloned());
                words
            }
            Self::Command(command) => words(COMMAND, &[command]),
            Self::Link(address) => words(LINK, &[address]),
            Self::Tool(tool) => words(TOOL, &[tool.name()]),
            Self::Component(component) => words(COMPONENT, &[component.id]),
            Self::Startup => words(STARTUP, &[]),
            Self::Prepare => words(PREPARE, &[]),
        }
    }

    /// Reads arguments; those that begin otherwise name a file.
    #[must_use]
    pub fn parse(words: &[String]) -> Option<Self> {
        let (first, rest) = words.split_first()?;
        Some(match first.as_str() {
            PROGRAM => {
                let (id, arguments) = rest.split_first()?;
                Self::Program {
                    id: id.clone(),
                    arguments: arguments.to_vec(),
                }
            }
            FILE => Self::parse(rest).filter(|file| matches!(file, Self::File { .. }))?,
            COMMAND => Self::Command(rest.first()?.clone()),
            LINK => Self::Link(rest.first()?.clone()),
            TOOL => Self::Tool(Tool::named(rest.first()?)?),
            COMPONENT => Self::Component(Component::named(rest.first()?)?),
            STARTUP => Self::Startup,
            PREPARE => Self::Prepare,
            path => Self::File {
                path: path.into(),
                arguments: rest.to_vec(),
            },
        })
    }
}
