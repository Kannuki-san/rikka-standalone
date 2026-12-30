mod desktop;
pub(crate) mod exchange;

use std::collections::HashMap;
use std::sync::Arc;

use rikka_encoding::to_utf16_bytes;
use rikka_nt_kernel::subsystem::{CodePage, code_page, current_thread_id, system_language};
use rikka_nt_shared::{Condvar, Mutex};

use self::exchange::{bitmap_from_dib, dib_from_bitmap, terminated_text};
use crate::messages::{post, send};
use crate::session::Session;

pub(crate) const TEXT_ANSI: u32 = 1;
const BITMAP: u32 = 2;
const TEXT_OEM: u32 = 7;
const DIB: u32 = 8;
const TEXT_UNICODE: u32 = 13;
const LOCALE: u32 = 16;
const DIB_WITH_PROFILE: u32 = 17;
const FIRST_NAMED: u32 = 0xc000;

const WM_RENDERFORMAT: u32 = 0x0305;
const WM_DESTROYCLIPBOARD: u32 = 0x0307;
const WM_CLIPBOARDUPDATE: u32 = 0x031d;
const WM_DRAWCLIPBOARD: u32 = 0x0308;
const WM_CHANGECBCHAIN: u32 = 0x030d;

#[derive(Clone, Debug)]
pub(crate) enum Contents {
    Memory(Arc<Vec<u8>>),
    Handle(u64),
    Delayed,
    Offered(String),
}

#[derive(Clone, Debug)]
struct Entry {
    format: u32,
    contents: Contents,
    is_made: bool,
    letters: CodePage<'static>,
    language: u16,
}

impl Entry {
    fn new(format: u32, contents: Contents, is_made: bool) -> Self {
        Self {
            format,
            contents,
            is_made,
            letters: code_page(),
            language: system_language(),
        }
    }

    fn is_made_for_others(&self) -> bool {
        let is_text = matches!(self.format, TEXT_ANSI | TEXT_OEM | TEXT_UNICODE);
        self.is_made && is_text && self.letters.number() != code_page().number()
    }
}

#[derive(Debug, Default)]
struct State {
    opened: Option<(u32, u32)>,
    owner: u32,
    entries: Vec<Entry>,
    is_changed: bool,
    sequence: u32,
    listeners: Vec<u32>,
    viewer: u32,
    transfers: HashMap<u64, Arc<Vec<u8>>>,
    transfer_count: u64,
    withheld: Vec<u32>,
    changes: u32,
    keeper: Keeper,
    has_news: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Keeper {
    #[default]
    None,
    Started,
    Process(u32),
}

impl State {
    fn handle_to(&mut self, bytes: Arc<Vec<u8>>) -> u64 {
        const FIRST: u64 = 0x10_0000;
        let mut known = self.transfers.iter();
        if let Some((handle, _)) = known.find(|(_, known)| Arc::ptr_eq(known, &bytes)) {
            return *handle;
        }
        self.transfer_count += 1;
        let handle = FIRST + self.transfer_count * 4;
        self.transfers.insert(handle, bytes);
        handle
    }
}

#[derive(Default)]
pub(crate) struct Clipboard {
    state: Mutex<State>,
    news: Condvar,
}

impl std::fmt::Debug for Clipboard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Clipboard")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Clipboard {
    fn announce(&self, session: &Session) {
        let (listeners, viewer) = {
            let state = self.state.lock();
            (state.listeners.clone(), state.viewer)
        };
        if viewer != 0 {
            post(session, viewer, WM_DRAWCLIPBOARD, 0, 0);
        }
        for window in listeners {
            post(session, window, WM_CLIPBOARDUPDATE, 0, 0);
        }
    }

    pub(crate) fn open(&self, window: u32) -> bool {
        let thread = current_thread_id();
        let mut state = self.state.lock();
        match state.opened {
            Some((opener, for_window)) if opener != thread || for_window != window => false,
            opened => {
                if opened.is_none() {
                    state.transfers.clear();
                }
                state.opened = Some((thread, window));
                true
            }
        }
    }

    fn is_open_here(&self) -> bool {
        let thread = current_thread_id();
        self.state
            .lock()
            .opened
            .is_some_and(|(opener, _)| opener == thread)
    }

    pub(crate) fn close(&self, session: &Session) -> bool {
        if !self.is_open_here() {
            return false;
        }
        let is_changed = {
            let mut state = self.state.lock();
            state.opened = None;
            let is_changed = std::mem::take(&mut state.is_changed);
            if is_changed {
                state.changes = state.changes.wrapping_add(1);
            }
            is_changed
        };
        if is_changed {
            self.news.notify_all();
            self.announce(session);
        }
        true
    }

    pub(crate) fn empty(&self, session: &Session) -> bool {
        if !self.is_open_here() {
            return false;
        }
        let owner = self.state.lock().owner;
        if owner != 0 {
            send(session, owner, WM_DESTROYCLIPBOARD, 0, 0);
        }
        let mut state = self.state.lock();
        state.entries.clear();
        state.withheld.clear();
        state.owner = state.opened.map_or(0, |(_, window)| window);
        state.is_changed = true;
        state.sequence += 1;
        true
    }

    pub(crate) fn begin_transfer(&self, bytes: Vec<u8>) -> u64 {
        self.state.lock().handle_to(Arc::new(bytes))
    }

    pub(crate) fn transfer(&self, handle: u64) -> Option<Arc<Vec<u8>>> {
        self.state.lock().transfers.get(&handle).cloned()
    }

    pub(crate) fn set(&self, format: u32, handle: u64, is_memory: bool, is_made: bool) {
        let mut state = self.state.lock();
        let is_awaited =
            |entry: &Entry| entry.format == format && matches!(entry.contents, Contents::Delayed);
        let is_promised = state.entries.iter().any(is_awaited);
        let contents = match handle {
            0 => Contents::Delayed,
            handle if is_memory => match state.transfers.get(&handle) {
                Some(bytes) => Contents::Memory(bytes.clone()),
                None => return,
            },
            handle => Contents::Handle(handle),
        };
        if let Some(entry) = state
            .entries
            .iter_mut()
            .find(|entry| entry.format == format)
        {
            *entry = Entry::new(format, contents, entry.is_made);
        } else {
            state.entries.push(Entry::new(format, contents, is_made));
        }
        if !is_promised && !is_made {
            state.is_changed = true;
            state.sequence += 1;
        }
    }

    fn origin_of(&self, format: u32) -> Option<(CodePage<'static>, u16)> {
        let state = self.state.lock();
        let entry = state.entries.iter().find(|entry| entry.format == format)?;
        Some((entry.letters, entry.language))
    }

    fn own_formats(&self) -> Vec<u32> {
        let state = self.state.lock();
        let given = state.entries.iter().filter(|entry| !entry.is_made);
        given.map(|entry| entry.format).collect()
    }

    pub(crate) fn formats(&self) -> Vec<u32> {
        const TEXTS: &[u32] = &[TEXT_UNICODE, LOCALE, TEXT_ANSI, TEXT_OEM];
        const PICTURES: &[u32] = &[DIB, BITMAP, DIB_WITH_PROFILE];
        let mut formats = self.own_formats();
        for family in [TEXTS, PICTURES] {
            let has_any = family
                .iter()
                .any(|format| *format != LOCALE && formats.contains(format));
            if has_any {
                let missing = family.iter().filter(|format| !formats.contains(format));
                let missing = missing.copied().collect::<Vec<_>>();
                formats.extend(missing);
            }
        }
        formats
    }

    fn source_of(&self, format: u32) -> Option<u32> {
        let state = self.state.lock();
        let candidates: &[u32] = match format {
            TEXT_ANSI | TEXT_OEM | TEXT_UNICODE => &[format, TEXT_UNICODE, TEXT_ANSI, TEXT_OEM],
            BITMAP | DIB | DIB_WITH_PROFILE => &[format, DIB, BITMAP, DIB_WITH_PROFILE],
            _ => &[format],
        };
        candidates.iter().copied().find(|format| {
            let mut entries = state.entries.iter();
            entries.any(|entry| entry.format == *format && !entry.is_made_for_others())
        })
    }

    fn contents(&self, session: &Session, format: u32) -> Option<Contents> {
        let find = || {
            let state = self.state.lock();
            let entry = state.entries.iter().find(|entry| entry.format == format)?;
            Some((entry.contents.clone(), state.owner))
        };
        let (contents, owner) = find()?;
        match contents {
            Contents::Delayed => {
                send(session, owner, WM_RENDERFORMAT, format.into(), 0);
                match find()?.0 {
                    Contents::Delayed => None,
                    made => Some(made),
                }
            }
            Contents::Offered(mime) => {
                let bytes = desktop::read(session, format, &mime)?;
                let contents = Contents::Memory(Arc::new(bytes));
                let mut state = self.state.lock();
                if let Some(entry) = state
                    .entries
                    .iter_mut()
                    .find(|entry| entry.format == format)
                {
                    entry.contents = contents.clone();
                }
                Some(contents)
            }
            known => Some(known),
        }
    }

    fn bytes(&self, session: &Session, format: u32) -> Option<Arc<Vec<u8>>> {
        match (format, self.contents(session, format)?) {
            (_, Contents::Memory(bytes)) => Some(bytes),
            (BITMAP, Contents::Handle(bitmap)) => {
                dib_from_bitmap(session, bitmap as u32).map(Arc::new)
            }
            _ => None,
        }
    }

    pub(crate) fn get(&self, session: &Session, format: u32) -> Option<(u32, u64, bool)> {
        let source = self.source_of(format);
        let contents = match source {
            Some(source) => self.contents(session, source)?,
            None if format == LOCALE => {
                let language = match self.source_of(TEXT_UNICODE)? {
                    TEXT_UNICODE => system_language(),
                    text => self.origin_of(text)?.1,
                };
                let locale = u32::from(language).to_le_bytes();
                Contents::Memory(Arc::new(locale.to_vec()))
            }
            None => return None,
        };
        let source = source.unwrap_or(format);
        let memory = |format: u32, bytes: Arc<Vec<u8>>| {
            let handle = self.state.lock().handle_to(bytes);
            Some((format, handle, true))
        };
        match (format, source, contents) {
            (BITMAP, DIB | DIB_WITH_PROFILE, Contents::Memory(bytes)) => {
                Some((BITMAP, bitmap_from_dib(&bytes)?.into(), false))
            }
            (DIB | DIB_WITH_PROFILE, BITMAP, Contents::Handle(bitmap)) => {
                let bytes = dib_from_bitmap(session, bitmap as u32)?;
                memory(DIB, Arc::new(bytes))
            }
            (TEXT_UNICODE, TEXT_ANSI, Contents::Memory(bytes)) => {
                let (letters, _) = self.origin_of(TEXT_ANSI)?;
                let text = terminated_text(letters, &bytes);
                let bytes = to_utf16_bytes(&format!("{text}\0"));
                memory(TEXT_UNICODE, Arc::new(bytes))
            }
            (_, source, Contents::Memory(bytes)) => memory(source, bytes),
            (_, source, Contents::Handle(handle)) => Some((source, handle, false)),
            _ => None,
        }
    }

    pub(crate) fn owner(&self) -> u32 {
        self.state.lock().owner
    }

    pub(crate) fn opener(&self) -> u32 {
        self.state.lock().opened.map_or(0, |(_, window)| window)
    }

    pub(crate) fn sequence(&self) -> u32 {
        self.state.lock().sequence
    }

    pub(crate) fn listen(&self, window: u32) -> bool {
        let mut state = self.state.lock();
        if state.listeners.contains(&window) {
            return false;
        }
        state.listeners.push(window);
        true
    }

    pub(crate) fn viewer(&self) -> u32 {
        self.state.lock().viewer
    }

    pub(crate) fn set_viewer(&self, session: &Session, window: u32) -> u32 {
        let before = std::mem::replace(&mut self.state.lock().viewer, window);
        if window != 0 {
            send(session, window, WM_DRAWCLIPBOARD, 0, 0);
        }
        before
    }

    pub(crate) fn remove_viewer(&self, session: &Session, window: u32, next: u32) -> bool {
        let first = {
            let mut state = self.state.lock();
            if state.viewer == window {
                state.viewer = next;
                return true;
            }
            state.viewer
        };
        first == 0 || send(session, first, WM_CHANGECBCHAIN, window.into(), next.into()) != 0
    }

    pub(crate) fn describe(&self, format: u32) -> Option<(bool, bool)> {
        let source = self.source_of(format)?;
        let state = self.state.lock();
        let mut entries = state.entries.iter();
        let entry = entries.find(|entry| entry.format == source)?;
        let is_delayed = matches!(entry.contents, Contents::Delayed);
        Some((is_delayed, source != format))
    }

    pub(crate) fn stop_listening(&self, window: u32) -> bool {
        let mut state = self.state.lock();
        let before = state.listeners.len();
        state.listeners.retain(|listener| *listener != window);
        state.listeners.len() < before
    }

    pub(crate) fn window_gone(&self, session: &Session, window: u32) {
        self.stop_listening(window);
        {
            let mut state = self.state.lock();
            if state.viewer == window {
                state.viewer = 0;
            }
        }
        if self.owner() != window {
            return;
        }
        for format in self.own_formats() {
            self.contents(session, format);
        }
        let mut state = self.state.lock();
        state.owner = 0;
        state
            .entries
            .retain(|entry| !matches!(entry.contents, Contents::Delayed));
        drop(state);
        self.tell_keeper();
    }
}
