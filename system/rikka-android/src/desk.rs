use std::io;
use std::process::{Command, Stdio};

use rikka_android_server::Desk;
use rikka_android_session::Question;

const PROGRAM: &str = "rikka-android-desk";
const ASKS: &str = "--ask";

/// The windows of the desktop that ask the person.
#[derive(Debug)]
pub(crate) struct Windows;

fn ask(question: &Question) -> io::Result<Vec<usize>> {
    let output = Command::new(rikka_open::companion(PROGRAM))
        .arg(ASKS)
        .arg(serde_json::to_string(question)?)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()?;
    match output.stdout.is_empty() {
        true => Ok(Vec::new()),
        false => Ok(serde_json::from_slice(&output.stdout)?),
    }
}

impl Desk for Windows {
    fn ask(&self, question: &Question) -> Vec<usize> {
        ask(question).unwrap_or_else(|error| {
            tracing::error!(%error, "failed to ask the person");
            Vec::new()
        })
    }

    fn open(&self, address: &str) -> io::Result<()> {
        rikka_open::open_link(address).map_err(io::Error::other)
    }
}
