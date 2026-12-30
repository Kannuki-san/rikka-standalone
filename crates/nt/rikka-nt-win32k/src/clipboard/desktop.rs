use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::OnceLock;
use std::thread::Builder;

use rikka_clipboard::{Change, Clipboard as Desktop, Selection};
use rikka_nt_kernel::subsystem::{process_id, run_beside_person};
use rikka_nt_shared::{Mutex, Private, spawn};

use super::exchange::{self, Given, Names};
use super::{Clipboard, Contents, Entry, Keeper, WM_DESTROYCLIPBOARD};
use crate::input::hand_over;
use crate::messages::post;
use crate::session::Session;
use crate::tasks::Task;

#[derive(Debug)]
struct Reader {
    mime: String,
    to: OwnedFd,
}

static WAITING: Mutex<Vec<Reader>> = Mutex::new(Vec::new());

fn desktop(session: &Session) -> Option<&'static Desktop> {
    static CONNECTION: OnceLock<Option<Desktop>> = OnceLock::new();
    let connect = || {
        let _private = Private::enter();
        (!session.display.is_headless())
            .then(Desktop::connect)?
            .inspect_err(|error| tracing::warn!("no clipboard of the desktop: {error}"))
            .ok()
    };
    CONNECTION.get_or_init(connect).as_ref()
}

pub(super) fn read(session: &Session, format: u32, mime: &str) -> Option<Vec<u8>> {
    let desktop = desktop(session)?;
    let read = |mime: &str| {
        desktop
            .read(Selection::Clipboard, mime)
            .inspect_err(|error| tracing::warn!("failed to read clipboard: {error}"))
            .ok()
    };
    exchange::to_format(Names::of(session), format, mime, read)
}

fn keep() -> u32 {
    if let Ok(session) = Session::current() {
        session.clipboard.serve(session);
    }
    0
}

impl Clipboard {
    pub(crate) fn follow(&self, session: &Session) {
        {
            let mut state = self.state.lock();
            if state.keeper != Keeper::None || session.display.is_headless() {
                return;
            }
            state.keeper = Keeper::Started;
        }
        self.look(session);
        if let Err(status) = run_beside_person(keep) {
            tracing::error!(%status, "failed to start sharing clipboard");
        }
    }

    pub(crate) fn forget_process(&self, process: u32) {
        let mut state = self.state.lock();
        if state.keeper == Keeper::Process(process) {
            state.keeper = Keeper::None;
        }
    }

    fn look(&self, session: &Session) {
        let Some(desktop) = desktop(session) else {
            return;
        };
        match desktop.mime_types(Selection::Clipboard) {
            Ok(offered) if self.state.lock().changes == 0 => self.take_over(session, &offered),
            Ok(_) => {}
            Err(error) => tracing::debug!("nothing on the clipboard: {error}"),
        }
    }

    fn serve(&self, session: &Session) {
        let Some(desktop) = desktop(session) else {
            return;
        };
        self.state.lock().keeper = Keeper::Process(process_id());
        let watched = {
            let _private = Private::enter();
            desktop.watch(|change| {
                let _shared = Private::leave();
                if let Ok(session) = Session::current() {
                    session.clipboard.changed_elsewhere(session, change);
                }
            })
        };
        if let Err(error) = watched {
            tracing::warn!("failed to watch the clipboard of the desktop: {error}");
        }
        let mut published = 0;
        loop {
            let changes = {
                let state = self.state.lock();
                let is_idle =
                    |state: &mut super::State| state.changes == published && !state.has_news;
                let mut state = self.news.wait_while(state, is_idle);
                state.has_news = false;
                state.changes
            };
            if changes != published {
                published = changes;
                self.publish(session, desktop);
            }
            self.answer(session);
        }
    }

    fn changed_elsewhere(&self, session: &Session, change: &Change) {
        if change.selection() != Selection::Clipboard || change.is_ours() {
            return;
        }
        let owner = self.owner();
        self.take_over(session, change.mime_types());
        if owner != 0 {
            post(session, owner, WM_DESTROYCLIPBOARD, 0, 0);
        }
        self.announce(session);
    }

    fn take_over(&self, session: &Session, offered: &[String]) {
        let formats = exchange::formats_of(session, Names::of(session), offered);
        let entries = formats
            .into_iter()
            .map(|(format, mime)| Entry::new(format, Contents::Offered(mime), false));
        let entries = entries.collect();
        let mut state = self.state.lock();
        state.entries = entries;
        state.withheld.clear();
        state.owner = 0;
        state.sequence += 1;
    }

    fn publish(&self, session: &Session, desktop: &Desktop) {
        let is_foreign = {
            let state = self.state.lock();
            let mut entries = state.entries.iter();
            entries.any(|entry| matches!(entry.contents, Contents::Offered(_)))
        };
        if is_foreign {
            return;
        }
        let formats = self.own_formats();
        let given = Given {
            formats: &formats,
            read: &|_| None,
        };
        let types = given.types(session, Names::of(session));
        let _private = Private::enter();
        let done = if types.is_empty() {
            desktop.clear(Selection::Clipboard)
        } else {
            desktop.publish_deferred(Selection::Clipboard, types, |mime, to| {
                let _shared = Private::leave();
                if let Ok(session) = Session::current() {
                    let mime = mime.to_owned();
                    WAITING.lock().push(Reader { mime, to });
                    session.clipboard.tell_keeper();
                }
            })
        };
        if let Err(error) = done {
            tracing::warn!("failed to share clipboard: {error}");
        }
    }

    pub(super) fn tell_keeper(&self) {
        self.state.lock().has_news = true;
        self.news.notify_all();
    }

    fn answer(&self, session: &Session) {
        let readers = std::mem::take(&mut *WAITING.lock());
        let names = Names::of(session);
        for reader in readers {
            let formats = self.own_formats();
            let given = Given {
                formats: &formats,
                read: &|format| self.bytes_there(session, format),
            };
            let Some(source) = given.source_of(session, names, &reader.mime) else {
                continue;
            };
            if self.is_awaited(source) {
                hand_over(session, self.owner(), Task::Render(source));
                WAITING.lock().push(reader);
                continue;
            }
            let bytes = self
                .origin_of(source)
                .and_then(|(letters, _)| given.render(session, names, &reader.mime, letters));
            send_to(reader.to, bytes.unwrap_or_default());
        }
    }

    fn is_awaited(&self, format: u32) -> bool {
        let state = self.state.lock();
        let is_delayed =
            |entry: &Entry| entry.format == format && matches!(entry.contents, Contents::Delayed);
        state.owner != 0
            && !state.withheld.contains(&format)
            && state.entries.iter().any(is_delayed)
    }

    fn bytes_there(&self, session: &Session, format: u32) -> Option<std::sync::Arc<Vec<u8>>> {
        let is_delayed = {
            let state = self.state.lock();
            let mut entries = state.entries.iter();
            let entry = entries.find(|entry| entry.format == format)?;
            matches!(entry.contents, Contents::Delayed)
        };
        (!is_delayed).then(|| self.bytes(session, format)).flatten()
    }

    pub(crate) fn render(&self, session: &Session, format: u32) {
        if self.contents(session, format).is_none() {
            self.state.lock().withheld.push(format);
        }
        self.tell_keeper();
    }
}

fn send_to(to: OwnedFd, bytes: Vec<u8>) {
    let write = move || {
        if let Err(error) = File::from(to).write_all(&bytes) {
            tracing::debug!("reader of clipboard went away: {error}");
        }
    };
    let builder = Builder::new().name("rikka-nt-clip".to_owned());
    if let Err(error) = spawn(builder, write) {
        tracing::warn!("failed to answer reader of clipboard: {error}");
    }
}
