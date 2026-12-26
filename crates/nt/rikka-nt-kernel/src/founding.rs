use std::io;
use std::os::unix::net::UnixStream;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Host, Private, Server};

use crate::logon::{known_account, set_up};
use crate::session::{self, Place, Session};
use crate::subsystem::Subsystem;
use crate::volume::Volume;
use crate::{Error, Result};

struct Founding {
    process: u32,
}

impl Host for Founding {
    fn connected(&mut self, _server: &mut Server, _stream: UnixStream) {}

    fn left(&mut self, _server: &mut Server, process: u32, raw: i32) {
        session::bury(process, raw);
        if process == self.process {
            for part in Session::current().processes() {
                part.terminate(NtStatus::SUCCESS);
            }
        }
    }

    fn stays(&self) -> bool {
        false
    }
}

fn found(place: &Place, subsystem: Option<Box<dyn Subsystem>>) -> Result<()> {
    Session::start(place, subsystem)?;
    let mut server = Server::new()?;
    let _private = Private::enter();
    let process = session::start_helper(&mut server, set_up)?;
    server.serve(None, &mut Founding { process })?;
    Ok(())
}

pub(crate) fn prepare(
    place: &Place,
    subsystem: impl FnOnce() -> Option<Box<dyn Subsystem>>,
) -> Result<Option<Box<dyn Subsystem>>> {
    let volume = Volume::layered(place.root.clone(), place.base.clone());
    if known_account(&volume).is_some() {
        return Ok(subsystem());
    }
    match unsafe { libc::fork() } {
        -1 => return Err(io::Error::last_os_error().into()),
        0 => {
            let founded = found(place, subsystem());
            if let Err(error) = &founded {
                tracing::error!("failed to set up: {error}");
            }
            unsafe { libc::_exit(founded.is_err().into()) }
        }
        process => {
            let mut status = 0;
            unsafe { libc::waitpid(process, &raw mut status, 0) };
        }
    }
    if known_account(&volume).is_none() {
        return Err(Error::Refused("the person could not log on".to_owned()));
    }
    Ok(subsystem())
}
