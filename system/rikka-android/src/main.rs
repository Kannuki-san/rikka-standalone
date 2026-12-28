mod custom;
mod desk;
mod entries;
mod keeper;
mod looks;
mod process;
mod requests;
mod session;
mod system;

use std::ffi::OsString;
use std::process::ExitCode;

use rikka_android_home::Home;
use rikka_android_session::Service;
use rikka_dirs::Paths;

const USAGE: &str = "usage: rikka-android [--listens | --with-desktop]
       rikka-android --run [--user <number>] <program> [arguments]";

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

/// What this process is started for.
#[derive(Debug)]
enum Wish {
    /// Serve the apps of the person.
    Session(Begun),
    /// Run one of Android's own programs.
    Program {
        user: u32,
        program: String,
        arguments: Vec<String>,
    },
}

/// Who started a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Begun {
    /// Somebody who made the socket for it.
    ByRequest,
    WithDesktop,
    ByHand,
}

impl Wish {
    fn parse(arguments: impl Iterator<Item = OsString>) -> Option<Self> {
        let mut arguments = arguments.map(|argument| argument.into_string().ok());
        let begun = match arguments.next() {
            None => Begun::ByHand,
            Some(Some(option)) if option == Service::LISTENER_OPTION => Begun::ByRequest,
            Some(Some(option)) if option == Home::WITH_DESKTOP => Begun::WithDesktop,
            Some(Some(option)) if option == "--run" => {
                let mut user = rikka_android_root::ROOT;
                let mut program = arguments.next()??;
                if program == "--user" {
                    user = arguments.next()??.parse().ok()?;
                    program = arguments.next()??;
                }
                return Some(Self::Program {
                    user,
                    program,
                    arguments: arguments.collect::<Option<_>>()?,
                });
            }
            Some(_) => return None,
        };
        arguments.next().is_none().then_some(Self::Session(begun))
    }
}

fn main() -> ExitCode {
    rikka_log::install("warn");
    let Some(wish) = Wish::parse(std::env::args_os().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match run(wish) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            report(&*error);
            ExitCode::FAILURE
        }
    }
}

fn run(wish: Wish) -> Outcome<u8> {
    let home = Home::of_person(&Paths::resolve()?);
    session::run(&home, wish)
}

fn report(error: &dyn std::error::Error) {
    tracing::error!("{}", explain(error));
}

/// An error with everything that led to it.
fn explain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        text.push_str(": ");
        text.push_str(&error.to_string());
        source = error.source();
    }
    text
}
