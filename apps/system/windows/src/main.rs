mod opener;
mod view;

use std::path::Path;
use std::process::ExitCode;

use rikka_app::prelude::*;
use rikka_nt_launch::{Invocation, Launcher};

use crate::opener::Opener;

const APPLICATION: &str = "rikka-windows";

rikka_app::global_allocator!();

fn open_at_once(launcher: &Launcher, file: &Path) -> bool {
    let is_ready = launcher
        .home()
        .read()
        .is_ok_and(|known| known.config.has_runtimes && known.base.is_some());
    is_ready && launcher.knows(file) && launcher.start(&invocation(file)).is_ok()
}

fn invocation(file: &Path) -> Invocation {
    Invocation::File {
        path: file.to_owned(),
        arguments: Vec::new(),
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let launched = LaunchRequest::from_arguments(std::env::args_os());
    let file = launched.paths().into_iter().next();
    let launcher = Launcher::new()?;
    if file
        .as_ref()
        .is_some_and(|file| open_at_once(&launcher, file))
    {
        return Ok(());
    }
    let window = Window::new(
        move |sender| Opener::new(sender, launcher.clone(), file.clone()),
        view::view,
    );
    App::new(APPLICATION)
        .i18n(rikka_i18n::embedded!())
        .window(
            window
                .title(tr!("windows.title"))
                .size(560.0, 360.0)
                .resizable(false)
                .on_start(Opener::start),
        )
        .run()?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{APPLICATION}: {error}");
            ExitCode::FAILURE
        }
    }
}
