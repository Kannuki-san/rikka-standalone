use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Condvar, Mutex, Private, leave_files};

use crate::process::Process;
use crate::saved_theme;
use crate::session::{Session, run_for_person};
use crate::user_calls::UserCalls;

const FOLDERS: [&str; 2] = ["\\Sessions\\1\\Windows", "\\Windows"];
const ROOT: &str = "\\Sessions\\1\\Windows\\ThemeSection";
const LIMIT: Duration = Duration::from_secs(20);

static IS_LOADER: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Unasked,
    Underway,
    Done,
}

#[derive(Debug, Default)]
pub(crate) struct Themes {
    state: Mutex<State>,
    changed: Condvar,
}

impl Themes {
    pub(crate) fn prepare_for(&self, path: &str) {
        let is_wanted = path.eq_ignore_ascii_case(ROOT)
            && !IS_LOADER.load(Ordering::Relaxed)
            && Process::current().session() != 0;
        if !is_wanted {
            return;
        }
        let mut state = self.state.lock();
        if *state == State::Unasked {
            *state = State::Underway;
            drop(state);
            let _shared = Private::leave();
            let restored = saved_theme::restore(Session::current()).unwrap_or_else(|error| {
                tracing::warn!("failed to bring back theme: {error}");
                false
            });
            if restored {
                self.finish();
            } else if let Err(status) = run_for_person(load) {
                tracing::error!(%status, "failed to start loading theme");
                self.finish();
            }
            state = self.state.lock();
        }
        let is_underway = |state: &mut State| *state == State::Underway;
        let (_, waited) = self.changed.wait_timeout_while(state, LIMIT, is_underway);
        if waited.timed_out() {
            tracing::error!("theme takes too long");
        }
    }

    fn finish(&self) {
        *self.state.lock() = State::Done;
        self.changed.notify_all();
    }
}

fn load() -> u32 {
    IS_LOADER.store(true, Ordering::Relaxed);
    let session = Session::current();
    let loaded = load_sections().and_then(|()| {
        let mut folders = FOLDERS.into_iter();
        folders.try_for_each(|folder| session.namespace.keep_all(folder))
    });
    if let Err(status) = loaded {
        tracing::error!(%status, "failed to load theme");
    } else if let Err(error) = saved_theme::store(session, &FOLDERS) {
        tracing::warn!("failed to keep theme: {error}");
    }
    leave_files();
    session.themes.finish();
    loaded.map_or_else(|status| status.0, |()| 0)
}

fn load_sections() -> Result<(), NtStatus> {
    let calls = UserCalls::new()?;
    let library = calls.load("uxinit.dll")?;
    match calls.call(library, "ThemesOnEarlyCreateSession", &[])? as u32 {
        0 => Ok(()),
        error => {
            tracing::debug!(error, "no theme");
            Err(NtStatus::UNSUCCESSFUL)
        }
    }
}
