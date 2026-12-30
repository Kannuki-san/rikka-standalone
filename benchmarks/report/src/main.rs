use std::process::ExitCode;

use bench_report::{Result, Workspace, render};

fn main() -> ExitCode {
    match rewrite() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn rewrite() -> Result<()> {
    let workspace = Workspace::find()?;
    render(workspace.folder())?.write(workspace.folder())
}
