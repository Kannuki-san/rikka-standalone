mod custom;
mod keeper;
mod place;
mod process;
mod session;
mod system;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use rikka_dirs::Paths;

use crate::place::Place;

const USAGE: &str = "usage: rikka-android [--install <file.apk>] [--open <package>]
       rikka-android --run [--user <number>] <program> [arguments]";

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

/// What somebody wants of Android.
#[derive(Debug)]
enum Wish {
    /// Install packages, then open an app.
    Apps {
        install: Vec<PathBuf>,
        open: Option<String>,
    },
    /// Run one of Android's own programs.
    Program {
        user: u32,
        program: String,
        arguments: Vec<String>,
    },
}

impl Wish {
    fn parse(arguments: impl Iterator<Item = OsString>) -> Option<Self> {
        let mut arguments = arguments.peekable();
        if arguments.next_if(|first| first == "--run").is_some() {
            let mut arguments = arguments.map(|argument| argument.into_string().ok());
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
        let (mut install, mut open) = (Vec::new(), None);
        while let Some(option) = arguments.next() {
            match option.to_str()? {
                "--install" => install.push(std::path::absolute(arguments.next()?).ok()?),
                "--open" => open = Some(arguments.next()?.into_string().ok()?),
                _ => return None,
            }
        }
        (!install.is_empty() || open.is_some()).then_some(Self::Apps { install, open })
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
    let place = Place::find(&Paths::resolve()?)?;
    session::run(&place, wish)
}

fn report(error: &dyn std::error::Error) {
    eprint!("{error}");
    let mut source = error.source();
    while let Some(error) = source {
        eprint!(": {error}");
        source = error.source();
    }
    eprintln!();
}
