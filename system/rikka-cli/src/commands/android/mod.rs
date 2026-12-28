mod listed;

use std::io::{self, IsTerminal as _, Write as _};

use cli_command::AndroidCommand;
use rikka_android_home::{CancelToken, GoogleServices, Home, Progress, Release, Stage};
use rikka_android_session::Session;
use rikka_dirs::Paths;

use self::listed::{Standing, apps, permissions};
use crate::error::Result;
use crate::printer::Printer;

pub(super) fn run(command: AndroidCommand, printer: Printer) -> Result<()> {
    let home = Home::of_person(&Paths::resolve()?);
    let session = Session::new(home.clone());
    match command {
        AndroidCommand::Prepare => prepare(&home)?,
        AndroidCommand::Status => return printer.report(&Standing::of(&home, &session)),
        AndroidCommand::Apps => return printer.report(&apps(session.apps()?)),
        AndroidCommand::Install { files } => {
            for file in files {
                let app = session.install(&file)?;
                writeln!(io::stdout().lock(), "{}", app.package)?;
            }
        }
        AndroidCommand::Remove { app } => session.uninstall(&app)?,
        AndroidCommand::Open { app, files } if files.is_empty() => session.open(&app)?,
        AndroidCommand::Open { app, files } => session.open_files(&app, &files)?,
        AndroidCommand::OpenAddress { address } => session.open_address(&address)?,
        AndroidCommand::Permissions { app } => {
            return printer.report(&permissions(session.permissions(&app)?));
        }
        AndroidCommand::Allow { app, permission } => session.grant(&app, &permission, true)?,
        AndroidCommand::Deny { app, permission } => session.grant(&app, &permission, false)?,
        AndroidCommand::Stop { app } => session.stop(app.as_deref())?,
        AndroidCommand::AddGoogleServices => add_google_services(&session)?,
        AndroidCommand::RemoveGoogleServices => session.remove_google_services()?,
        AndroidCommand::Folder => {
            writeln!(io::stdout().lock(), "{}", home.data().display())?;
        }
    }
    Ok(())
}

fn add_google_services(session: &Session) -> Result<()> {
    let shows_progress = io::stderr().is_terminal();
    let services = GoogleServices::newest()?;
    session.add_google_services(&services, &CancelToken::new(), move |fraction| {
        if shows_progress {
            eprint!("\rDownloading: {:3.0}%   ", fraction * 100.0);
        }
    })?;
    if shows_progress {
        eprintln!();
    }
    Ok(())
}

fn prepare(home: &Home) -> Result<()> {
    let shows_progress = io::stderr().is_terminal();
    let show = move |progress: Progress| {
        let deed = match progress.stage {
            Stage::Downloading => "Downloading",
            Stage::Unpacking => "Unpacking",
        };
        if shows_progress {
            eprint!("\r{deed}: {:3.0}%   ", progress.fraction() * 100.0);
        }
    };
    home.install(&Release::pinned(), &CancelToken::new(), show)?;
    if shows_progress {
        eprintln!();
    }
    Ok(())
}
