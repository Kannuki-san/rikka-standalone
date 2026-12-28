use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rikka_android_server::{Desk, Pick, Wish};
use rikka_android_session::Question;
use rikka_dialog::{Chooser, ChooserResponse, Filter};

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

fn chooser(pick: &Pick) -> Chooser {
    match &pick.wish {
        Wish::Files { types, is_several } => {
            let chooser = Chooser::open(&pick.title).multiple(*is_several);
            let is_any = |kind: &String| kind == "*/*";
            if types.is_empty() || types.iter().any(is_any) {
                return chooser;
            }
            let filter = Filter::named(types.join(", "));
            chooser.filter(types.iter().fold(filter, Filter::mime_type))
        }
        Wish::Folder => Chooser::open(&pick.title).directory(true),
        Wish::NewFile { name } => Chooser::save(&pick.title).current_name(name),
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

    fn open_file(&self, file: &Path) -> io::Result<()> {
        rikka_open::open(&file.to_string_lossy()).map_err(io::Error::other)
    }

    fn pick(&self, pick: &Pick) -> Vec<PathBuf> {
        match chooser(pick).run() {
            Ok(ChooserResponse::Files(files)) => files,
            Ok(ChooserResponse::Cancelled) => Vec::new(),
            Err(error) => {
                tracing::error!(%error, "failed to have the person pick files");
                Vec::new()
            }
        }
    }
}
