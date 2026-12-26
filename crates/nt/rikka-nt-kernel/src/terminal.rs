use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::termios::{OptionalActions, Termios};

pub(crate) struct Keeper {
    screen: OwnedFd,
    modes: Termios,
}

impl Keeper {
    pub(crate) fn start() -> io::Result<Option<(Self, OwnedFd)>> {
        let (input, output, error) = (io::stdin(), io::stdout(), io::stderr());
        let streams = [input.as_fd(), output.as_fd(), error.as_fd()];
        let Some(screen) = streams
            .into_iter()
            .find(|stream| rustix::termios::isatty(stream))
        else {
            return Ok(None);
        };
        let keeper = Self {
            modes: rustix::termios::tcgetattr(screen)?,
            screen: screen.try_clone_to_owned()?,
        };
        let (from, to) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
        let screen = keeper.screen.try_clone()?;
        let mut resizes = unsafe { std::mem::zeroed::<libc::sigset_t>() };
        unsafe {
            libc::sigemptyset(&raw mut resizes);
            libc::sigaddset(&raw mut resizes, libc::SIGWINCH);
            libc::pthread_sigmask(libc::SIG_BLOCK, &raw const resizes, std::ptr::null_mut());
        }
        std::thread::Builder::new()
            .name("rikka-nt-size".to_owned())
            .spawn(move || tell_sizes(screen.as_fd(), to.as_fd(), &resizes))?;
        Ok(Some((keeper, from)))
    }
}

fn tell_sizes(screen: BorrowedFd<'_>, to: BorrowedFd<'_>, resizes: &libc::sigset_t) {
    const RESIZE: u16 = 8;
    loop {
        let mut signal = 0;
        if unsafe { libc::sigwait(resizes, &raw mut signal) } != 0 {
            return;
        }
        let Ok(size) = rustix::termios::tcgetwinsize(screen) else {
            continue;
        };
        let packet = [RESIZE, size.ws_col, size.ws_row].map(u16::to_le_bytes);
        if rustix::io::write(to, packet.as_flattened()).is_err() {
            return;
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let restored =
            rustix::termios::tcsetattr(&self.screen, OptionalActions::Drain, &self.modes);
        if let Err(error) = restored {
            tracing::debug!("failed to restore the terminal: {error}");
        }
    }
}
