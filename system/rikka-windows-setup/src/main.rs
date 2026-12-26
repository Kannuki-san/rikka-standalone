mod error;
mod into;
mod serve;
mod setup;

use std::process::ExitCode;

const INTO: &str = "--into";
const USAGE: &str = "usage: rikka-windows-setup [--into <folder> <language>]";

fn run() -> error::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => zbus::block_on(serve::run()),
        [INTO, folder, language] => zbus::block_on(into::install(folder, language)),
        _ => Err(error::Error::Usage(USAGE)),
    }
}

fn main() -> ExitCode {
    rikka_log::install("info");
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
