use std::fs::{self, File};
use std::io::Write as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rikka_power_profiles::{Profile, ProfileHold};

use crate::error::{At, Error, Result};
use crate::target::Target;

const APPLICATION: &str = "rikka-windows";
const REASON: &str = "Running a Windows program";
const DETAILED: &str = "warn,rikka_nt=debug,rikka_nt_kernel=debug,rikka_nt_win32k=debug,\
                        rikka_nt_graphics=debug,rikka_nt_vulkan=debug";

#[derive(Debug)]
pub(crate) struct Plan<'a> {
    pub(crate) runtime: &'a Path,
    pub(crate) targets: &'a [Target],
    pub(crate) log: &'a Path,
    pub(crate) is_fast: bool,
    pub(crate) is_detailed: bool,
    pub(crate) has_secret_arguments: bool,
}

fn note(plan: &Plan<'_>, target: &Target, log: &mut File) {
    let arguments = match plan.has_secret_arguments {
        true => String::new(),
        false => target.arguments.join(" "),
    };
    let _ = writeln!(log, "{} {arguments}", target.program);
}

fn spawn(plan: &Plan<'_>, target: &Target, log: &File) -> Result<Child> {
    let mut command = Command::new(plan.runtime);
    command
        .args(["--with-children", "--window"])
        .arg(&target.program)
        .args(&target.arguments)
        .stdin(Stdio::null())
        .stdout(log.try_clone().at(plan.log)?)
        .stderr(log.try_clone().at(plan.log)?);
    if plan.is_detailed {
        command.env("RUST_LOG", DETAILED);
    }
    if let Some(folder) = &target.folder {
        command.current_dir(folder);
    }
    command.spawn().map_err(Error::Spawn)
}

fn begin_log(plan: &Plan<'_>) -> Result<File> {
    if let Some(folder) = plan.log.parent() {
        fs::create_dir_all(folder).at(folder)?;
    }
    File::create(plan.log).at(plan.log)
}

pub(crate) fn install(
    plan: &Plan<'_>,
    restart_code: Option<i32>,
) -> Result<(Option<i32>, Duration)> {
    const GOOD: [i32; 4] = [0, 1638 & 0xff, 1641 & 0xff, 3010 & 0xff];
    let mut log = begin_log(plan)?;
    let started = Instant::now();
    for target in plan.targets {
        note(plan, target, &mut log);
        let status = spawn(plan, target, &log)?.wait().map_err(Error::Spawn)?;
        let code = status.code();
        if !code.is_some_and(|code| GOOD.contains(&code) || restart_code == Some(code)) {
            return Ok((code, started.elapsed()));
        }
    }
    Ok((Some(0), started.elapsed()))
}

pub(crate) fn supervise(plan: &Plan<'_>) -> Result<(Option<i32>, Duration)> {
    let mut log = begin_log(plan)?;
    let hold = plan
        .is_fast
        .then(|| ProfileHold::acquire(Profile::Performance, REASON, APPLICATION));
    if let Some(Err(error)) = &hold {
        let _ = writeln!(log, "{error}");
    }
    let started = Instant::now();
    let mut children = Vec::new();
    for target in plan.targets {
        note(plan, target, &mut log);
        children.push(spawn(plan, target, &log)?);
    }
    let mut code = None;
    for (index, child) in children.iter_mut().enumerate() {
        let status = child.wait().map_err(Error::Spawn)?;
        if index == 0 {
            code = status.code();
        }
    }
    Ok((code, started.elapsed()))
}
