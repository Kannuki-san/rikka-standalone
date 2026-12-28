mod ask;
mod install;
mod page;

use std::process::ExitCode;

use rikka_android_home::Home;
use rikka_android_session::{Question, Session};
use rikka_app::prelude::*;
use rikka_dirs::Paths;

use crate::ask::Asker;
use crate::install::Installer;

const APPLICATION: &str = "rikka-android-desk";
const ASKS: &str = "--ask";

rikka_app::global_allocator!();

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some(ASKS) {
        let question = arguments.next().ok_or("nothing to ask")?;
        let over = arguments.next().map(WindowIdentifier::Wayland);
        return ask(serde_json::from_str(&question)?, over);
    }
    let launched = LaunchRequest::from_arguments(std::env::args_os());
    let file = launched.paths().into_iter().next();
    let home = Home::of_person(&Paths::resolve()?);
    let window = Window::new(
        move |sender| Installer::new(sender, home.clone(), file.clone()),
        install::view,
    );
    App::new(APPLICATION)
        .i18n(rikka_i18n::embedded!())
        .window(
            window
                .title(tr!("android.title"))
                .size(560.0, 400.0)
                .resizable(false)
                .on_start(Installer::start),
        )
        .run()?;
    Ok(())
}

fn ask(
    question: Question,
    over: Option<WindowIdentifier>,
) -> Result<(), Box<dyn std::error::Error>> {
    let height = ask::height(&question);
    let window = Window::new(move |_| Asker::new(question.clone()), ask::view);
    let window = window
        .title(tr!("android.title"))
        .size(460.0, height)
        .resizable(false);
    App::new(APPLICATION)
        .i18n(rikka_i18n::embedded!())
        .window(match over {
            Some(over) => window.parent(over),
            None => window,
        })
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

fn session(home: &Home) -> Session {
    Session::new(home.clone())
}
