use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

use crate::error::{Error, Result};
use crate::failure::Failure;
use crate::progress::{Meter, Progress, Reading, Stage};

pub(crate) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

const LITERAL: &str = ":(literal)";

pub(crate) struct Git {
    root: PathBuf,
    args: Vec<OsString>,
    variables: Vec<(&'static str, OsString)>,
    input: Option<Vec<u8>>,
    limit: Option<Duration>,
    differs: bool,
}

pub(crate) fn git(root: impl Into<PathBuf>) -> Git {
    Git {
        root: root.into(),
        args: Vec::new(),
        variables: Vec::new(),
        input: None,
        limit: None,
        differs: false,
    }
}

impl Git {
    #[must_use]
    pub(crate) fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    #[must_use]
    pub(crate) fn args<A: Into<OsString>>(mut self, args: impl IntoIterator<Item = A>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub(crate) fn paths(self, paths: impl IntoIterator<Item = PathBuf>) -> Self {
        self.input(pathspecs(paths))
    }

    #[must_use]
    pub(crate) fn input(mut self, input: Vec<u8>) -> Self {
        self.input = Some(input);
        self
    }

    #[must_use]
    pub(crate) fn env(mut self, name: &'static str, value: impl Into<OsString>) -> Self {
        self.variables.push((name, value.into()));
        self
    }

    #[must_use]
    pub(crate) fn limit(mut self, limit: Duration) -> Self {
        self.limit = Some(limit);
        self
    }

    #[must_use]
    pub(crate) fn differs(mut self, differs: bool) -> Self {
        self.differs = differs;
        self
    }

    pub(crate) fn read(self) -> Result<String> {
        self.read_bytes()
            .map(|output| String::from_utf8_lossy(&output).into_owned())
    }

    pub(crate) fn read_bytes(mut self) -> Result<Vec<u8>> {
        let input = self.input.take();
        let child = self
            .command()
            .stdin(match input {
                Some(_) => Stdio::piped(),
                None => Stdio::null(),
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| unavailable(&error, &self.root))?;
        let output = finished(child, input, self.limit).map_err(|error| match error.kind() {
            ErrorKind::TimedOut => Error::TooSlow(self.root.clone()),
            _ => Error::Unavailable(error.to_string()),
        })?;

        let code = output.status.code();
        if output.status.success() || (self.differs && code == Some(1)) {
            return Ok(output.stdout);
        }
        Err(Error::Refused(error_message(
            &output.stderr,
            &output.stdout,
            code,
        )))
    }

    pub(crate) fn run(self) -> Result<()> {
        self.read_bytes().map(|_| ())
    }

    pub(crate) fn transfer(
        self,
        stages: &[Stage],
        mut report: impl FnMut(Progress),
    ) -> Result<(), Failure> {
        let root = self.root.clone();
        let mut child = self
            .command()
            .env("LC_ALL", "C")
            .env("GIT_MERGE_AUTOEDIT", "no")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| Failure::Unavailable(unavailable(&error, &root)))?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");

        let (printed, said) = std::thread::scope(|scope| {
            let printing = std::thread::Builder::new()
                .name("rikka-git-output".to_owned())
                .spawn_scoped(scope, move || printed(stdout));
            let said = said(stderr, &mut Meter::new(stages), &mut report);
            let printed = match printing {
                Ok(printing) => printing.join().unwrap_or_default(),
                Err(error) => {
                    tracing::debug!(%error, "failed to read git output");
                    String::new()
                }
            };
            (printed, said)
        });

        let status = child
            .wait()
            .map_err(|error| Failure::Unavailable(Error::Unavailable(error.to_string())))?;
        match status.success() {
            true => Ok(()),
            false => Err(Failure::Refused {
                said,
                printed,
                code: status.code(),
            }),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.root)
            .args(["-c", "core.quotepath=false", "-c", "color.ui=false"])
            .args(&self.args)
            .envs(self.variables.iter().map(|(name, value)| (name, value)))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_PAGER", "cat")
            .env("PAGER", "cat")
            .env("TERM", "dumb");
        command
    }
}

fn finished(
    mut child: Child,
    input: Option<Vec<u8>>,
    limit: Option<Duration>,
) -> std::io::Result<Output> {
    let stdin = child.stdin.take().zip(input);
    let watched = match limit {
        Some(limit) => Some((
            pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?,
            limit,
        )),
        None => None,
    };
    let (ended, ending) = mpsc::channel::<()>();
    let is_late = &AtomicBool::new(false);

    let output = std::thread::scope(|scope| {
        if let Some((mut stdin, input)) = stdin {
            std::thread::Builder::new()
                .name("rikka-git-input".to_owned())
                .spawn_scoped(scope, move || {
                    if let Err(error) = stdin.write_all(&input) {
                        tracing::debug!(%error, "failed to write to git");
                    }
                })?;
        }
        if let Some((process, limit)) = watched {
            std::thread::Builder::new()
                .name("rikka-git-limit".to_owned())
                .spawn_scoped(scope, move || {
                    if ending.recv_timeout(limit) != Err(RecvTimeoutError::Timeout) {
                        return;
                    }
                    is_late.store(true, Ordering::Relaxed);
                    if let Err(error) = pidfd_send_signal(process, Signal::KILL) {
                        tracing::debug!(%error, "failed to stop git");
                    }
                })?;
        }
        let output = child.wait_with_output();
        drop(ended);
        output
    })?;
    match is_late.load(Ordering::Relaxed) {
        true => Err(ErrorKind::TimedOut.into()),
        false => Ok(output),
    }
}

fn printed(mut stdout: ChildStdout) -> String {
    let mut bytes = Vec::new();
    if let Err(error) = stdout.read_to_end(&mut bytes) {
        tracing::debug!(%error, "failed to read git output");
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn said(
    mut stderr: ChildStderr,
    meter: &mut Meter<'_>,
    report: &mut impl FnMut(Progress),
) -> Vec<String> {
    let mut said = Vec::new();
    let mut pending = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = match stderr.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                tracing::debug!(%error, "failed to read git progress");
                break;
            }
        };
        pending.extend_from_slice(&chunk[..read]);
        while let Some(end) = pending
            .iter()
            .position(|byte| matches!(byte, b'\r' | b'\n'))
        {
            let line: Vec<u8> = pending.drain(..=end).collect();
            heard(&line[..end], meter, report, &mut said);
        }
    }
    heard(&pending, meter, report, &mut said);
    said
}

fn heard(
    line: &[u8],
    meter: &mut Meter<'_>,
    report: &mut impl FnMut(Progress),
    said: &mut Vec<String>,
) {
    let line = String::from_utf8_lossy(line);
    let line = line.trim_end();
    if line.is_empty() {
        return;
    }
    match meter.read(line) {
        Reading::Moved(progress) => report(progress),
        Reading::Same => {}
        Reading::Other => said.push(line.to_owned()),
    }
}

fn unavailable(error: &std::io::Error, root: &Path) -> Error {
    Error::Unavailable(format!("{} in {}", error, root.display()))
}

pub(crate) fn error_message(stderr: &[u8], stdout: &[u8], code: Option<i32>) -> String {
    let output = [stderr, stdout]
        .into_iter()
        .map(|stream| String::from_utf8_lossy(stream).trim().to_owned())
        .find(|text| !text.is_empty());
    output.unwrap_or_else(|| match code {
        Some(code) => format!("git exited with status {code}"),
        None => "git was stopped".to_owned(),
    })
}

fn pathspecs(paths: impl IntoIterator<Item = PathBuf>) -> Vec<u8> {
    let mut pathspecs_bytes = Vec::new();
    for path in paths {
        pathspecs_bytes.extend_from_slice(LITERAL.as_bytes());
        pathspecs_bytes.extend_from_slice(path.to_string_lossy().as_bytes());
        pathspecs_bytes.push(0);
    }
    pathspecs_bytes
}

pub(crate) fn fields(output: &str) -> impl Iterator<Item = &str> {
    output.split('\0').filter(|field| !field.is_empty())
}
