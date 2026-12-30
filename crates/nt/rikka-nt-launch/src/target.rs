use std::fs;
use std::path::{Path, PathBuf};

use rikka_nt_home::{Drive, Installation, ProgramTarget, split_arguments, split_command};
use rikka_nt_shortcut::ShellLink;
use tempfile::TempDir;

use crate::error::{At, Error, Result};
use crate::invocation::{Invocation, Tool};

const SYSTEM: &str = "C:\\Windows\\System32";
const NOTHING: &str = "C:\\Windows\\System32\\whoami.exe";

const TEMPORARY: &str = "Windows/Temp";

#[derive(Debug)]
pub(crate) struct Programs {
    pub(crate) targets: Vec<Target>,
    _fetched: Option<TempDir>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) program: String,
    pub(crate) arguments: Vec<String>,
    pub(crate) folder: Option<PathBuf>,
}

impl Target {
    fn of_system(program: &str, arguments: Vec<String>, folder: Option<PathBuf>) -> Self {
        Self {
            program: format!("{SYSTEM}\\{program}"),
            arguments,
            folder,
        }
    }

    pub(crate) fn of_file(drive: &Drive, path: &Path, arguments: Vec<String>) -> Result<Self> {
        const DEEPEST: usize = 4;
        let mut path = path.to_owned();
        let mut arguments = arguments;
        for _ in 0..DEEPEST {
            if !path.is_file() {
                return Err(Error::Missing(path.display().to_string()));
            }
            let shown = drive.windows_path(&path);
            let folder = path.parent().map(Path::to_owned);
            let kind = path.extension().unwrap_or_default();
            let kind = kind.to_string_lossy().to_ascii_lowercase();
            let with = |first: &[&str], rest: Vec<String>| {
                let first = first.iter().map(|word| (*word).to_owned());
                first.chain([shown.clone()]).chain(rest).collect()
            };
            return Ok(match kind.as_str() {
                "msi" => Self::of_system("msiexec.exe", with(&["/i"], arguments), folder),
                "msp" => Self::of_system("msiexec.exe", with(&["/p"], arguments), folder),
                "bat" | "cmd" => Self::of_system("cmd.exe", with(&["/c"], arguments), folder),
                "reg" => Self {
                    program: Tool::RegistryEditor.program().to_owned(),
                    arguments: with(&[], arguments),
                    folder,
                },
                "ps1" => {
                    let options = ["-ExecutionPolicy", "Bypass", "-File"];
                    Self {
                        program: Tool::PowerShell.program().to_owned(),
                        arguments: with(&options, arguments),
                        folder,
                    }
                }
                "lnk" => {
                    let missing = || Error::Missing(path.display().to_string());
                    let bytes = fs::read(&path).map_err(|_| missing())?;
                    let link = ShellLink::parse(&bytes).map_err(|_| missing())?;
                    let target = link.target.as_deref();
                    let next = target.and_then(|target| drive.host_path(target));
                    let own = link.arguments.as_deref().unwrap_or_default();
                    let mut all = split_arguments(own);
                    all.append(&mut arguments);
                    arguments = all;
                    path = next.ok_or_else(missing)?;
                    continue;
                }
                _ => Self {
                    program: shown,
                    arguments,
                    folder,
                },
            });
        }
        Err(Error::Missing(path.display().to_string()))
    }

    fn of_command(drive: &Drive, command: &str) -> Result<Self> {
        let (program, arguments) = split_command(command);
        let arguments = split_arguments(&arguments);
        match drive.host_path(&program).filter(|path| path.is_file()) {
            Some(path) => Self::of_file(drive, &path, arguments),
            None if program.contains(['\\', '/']) => Err(Error::Missing(program)),
            None => Ok(Self {
                program,
                arguments,
                folder: None,
            }),
        }
    }

    fn of_link(installation: &Installation, drive: &Drive, address: &str) -> Result<Self> {
        let opener = installation.registry()?.opener(address);
        let (program, arguments) = opener.ok_or_else(|| Error::NoOpener(scheme_of(address)))?;
        let path = drive.host_path(&program).filter(|path| path.is_file());
        Self::of_file(drive, &path.ok_or(Error::Missing(program))?, arguments)
    }

    pub(crate) fn find(installation: &Installation, invocation: &Invocation) -> Result<Programs> {
        let drive = installation.drive();
        let targets = match invocation {
            Invocation::Program { id, arguments } => {
                let program = installation.config.program(id);
                let program = program.ok_or_else(|| Error::NoProgram(id.clone()))?;
                let mut target = match &program.target {
                    ProgramTarget::Executable(executable) => {
                        let missing = || Error::Missing(executable.clone());
                        let path = drive.host_path(executable).ok_or_else(missing)?;
                        Self::of_file(&drive, &path, split_arguments(&program.arguments))?
                    }
                    ProgramTarget::Address(address) => {
                        Self::of_link(installation, &drive, address)?
                    }
                };
                let files = arguments
                    .iter()
                    .map(|argument| shown_file(&drive, argument));
                target.arguments.extend(files);
                let folder = program.working_folder.as_deref();
                let folder = folder.and_then(|folder| drive.host_path(folder));
                if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
                    target.folder = Some(folder);
                }
                vec![target]
            }
            Invocation::File { path, arguments } => {
                vec![Self::of_file(&drive, path, arguments.clone())?]
            }
            Invocation::Command(command) => vec![Self::of_command(&drive, command)?],
            Invocation::Link(address) => vec![Self::of_link(installation, &drive, address)?],
            Invocation::Tool(tool) => vec![Self {
                program: tool.program().to_owned(),
                arguments: Vec::new(),
                folder: drive.host_path(&drive.home()),
            }],
            Invocation::Component(component) => {
                let folder = installation.drive_folder().join(TEMPORARY);
                fs::create_dir_all(&folder).at(&folder)?;
                let fetched = tempfile::tempdir_in(&folder).at(&folder)?;
                return Ok(Programs {
                    targets: component.fetch(fetched.path(), &drive)?,
                    _fetched: Some(fetched),
                });
            }
            Invocation::Startup => {
                let registry = installation.registry()?;
                let items = installation.startup_items(&registry).into_iter();
                let chosen = items.filter(|item| installation.config.startup.contains(&item.name));
                chosen
                    .filter_map(|item| Self::of_command(&drive, &item.command).ok())
                    .collect()
            }
            Invocation::Prepare => vec![Self {
                program: NOTHING.to_owned(),
                arguments: Vec::new(),
                folder: None,
            }],
        };
        Ok(Programs {
            targets,
            _fetched: None,
        })
    }
}

pub(crate) fn scheme_of(address: &str) -> String {
    let (scheme, _) = address.split_once(':').unwrap_or_default();
    scheme.to_owned()
}

fn shown_file(drive: &Drive, argument: &str) -> String {
    let path = Path::new(argument);
    if path.is_absolute() && path.exists() {
        drive.windows_path(path)
    } else {
        argument.to_owned()
    }
}
