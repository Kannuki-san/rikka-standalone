use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write as _;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread::Builder;

use rikka_nt_com::{HResult, Held, Outcome, Scratch, status_of};
use rikka_nt_kernel::subsystem::{
    User, Width, call_function, current_thread_id, windows_functions,
};
use rikka_nt_shared::{Mutex, spawn};
use rikka_nt_win32k::{
    Picture, bitmap_bytes, cancel_drag, clipboard_format, render_drag, start_drag,
};

use crate::format::{Format, MEMORY, Medium, PICTURE, STREAM};
use crate::{memory, picture};

const GET_DATA: usize = 3;
const ENUMERATE: usize = 8;
const NEXT: usize = 3;
const READ: usize = 3;
const CONTINUES: usize = 3;
const GIVE_FEEDBACK: usize = 4;

const DROPPED: HResult = HResult(0x0004_0100);
const CANCELLED: HResult = HResult(0x0004_0101);

const LEFT_BUTTON: u64 = 1;

#[derive(Debug, Default)]
struct Progress {
    taken: Option<u32>,
    is_over: bool,
    effect: Option<u32>,
}

#[derive(Debug)]
struct Source {
    data: Held,
    guide: Held,
    effects: u32,
    formats: Vec<Format>,
    progress: Mutex<Progress>,
}

static SOURCES: Mutex<BTreeMap<u32, Arc<Source>>> = Mutex::new(BTreeMap::new());

fn here() -> Option<Arc<Source>> {
    SOURCES.lock().get(&current_thread_id()).cloned()
}

pub(crate) fn own() -> Option<(Held, u32)> {
    let source = here()?;
    Some((Held::new(source.data.address()).ok()?, source.effects))
}

fn formats_of(data: &Held) -> Outcome<Vec<Format>> {
    const GET: u64 = 1;
    const MOST: usize = 256;
    let formats = data.get(ENUMERATE, &[GET])?;
    let scratch = Scratch::new()?;
    let mut found: Vec<Format> = Vec::new();
    while found.len() < MOST {
        let at = scratch.put(&[0; 64])?;
        if formats.call(NEXT, &[1, at, 0])? != HResult::OK {
            break;
        }
        let format = Format::read(at)?;
        let is_wanted = format.is_content() && format.media & (MEMORY | STREAM | PICTURE) != 0;
        if is_wanted && !found.iter().any(|known| known.number == format.number) {
            found.push(format);
        }
    }
    Ok(found)
}

fn read(data: &Held, format: &Format) -> Outcome<Vec<u8>> {
    let scratch = Scratch::new()?;
    let at = scratch.put(&[format.bytes(), vec![0; Medium::LEN]].concat())?;
    let medium_at = at + Format::len();
    data.call(GET_DATA, &[at, medium_at])?;
    let medium = Medium::read(medium_at)?;
    let bytes = match medium.kind {
        MEMORY => memory::read(medium.handle),
        STREAM => read_stream(medium.handle),
        PICTURE => bitmap_bytes(medium.handle).ok_or(HResult::FAILED),
        _ => Err(HResult::NOT_IMPLEMENTED),
    };
    memory::release_medium(medium_at);
    bytes
}

fn read_stream(stream: u64) -> Outcome<Vec<u8>> {
    const COUNT_LEN: usize = 8;
    const ROOM: usize = Scratch::LEN - COUNT_LEN;
    let stream = Held::new(stream)?;
    let scratch = Scratch::new()?;
    let mut bytes = Vec::new();
    loop {
        let count = scratch.put(&[0; COUNT_LEN])?;
        let to = count + COUNT_LEN as u64;
        stream.call(READ, &[to, ROOM as u64, count])?;
        let read = User::<u32>::new(count).read()? as usize;
        if read == 0 {
            return Ok(bytes);
        }
        bytes.extend(User::<u8>::new(to).read_all(read.min(ROOM))?);
    }
}

fn read_named(data: &Held, name: &str) -> Option<Vec<u8>> {
    let format = Format::new(clipboard_format(name), MEMORY | STREAM);
    read(data, &format).ok()
}

pub(crate) fn drag(data: u64, guide: u64, effects: u32, to: User<u32>) -> u32 {
    let done = || {
        let data = Held::new(data)?;
        let source = Arc::new(Source {
            formats: formats_of(&data)?,
            guide: Held::new(guide)?,
            data,
            effects,
            progress: Mutex::default(),
        });
        to.write(0)?;
        let thread = current_thread_id();
        if SOURCES.lock().contains_key(&thread) {
            return Err(HResult::FAILED);
        }
        SOURCES.lock().insert(thread, source.clone());
        let outcome = source.run();
        let gone = SOURCES.lock().remove(&thread);
        drop(gone);
        match outcome? {
            Some(effect) => {
                to.write(effect)?;
                Ok(DROPPED)
            }
            None => Ok(CANCELLED),
        }
    };
    status_of(done())
}

impl Source {
    fn picture(&self) -> Option<Picture> {
        picture::read(&read_named(&self.data, picture::FORMAT)?)
    }

    fn run(&self) -> Outcome<Option<u32>> {
        let numbers: Vec<_> = self.formats.iter().map(|format| format.number).collect();
        if !start_drag(&numbers, self.effects, self.picture()) {
            return Ok(None);
        }
        let waited = self.wait();
        if waited.is_err() {
            cancel_drag();
        }
        waited?;
        let progress = self.progress.lock();
        Ok(progress
            .effect
            .map(|effect| progress.taken.unwrap_or(effect)))
    }

    fn wait(&self) -> Outcome<()> {
        const MESSAGE_LEN: usize = 64;
        let names = [
            "GetMessageW",
            "TranslateMessage",
            "DispatchMessageW",
            "PostQuitMessage",
        ];
        let [get, translate, dispatch, quit] = windows_functions("user32.dll", names)?;
        let scratch = Scratch::new()?;
        let message = scratch.put(&[0; MESSAGE_LEN])?;
        while !self.progress.lock().is_over {
            match call_function(get, &[message, 0, 0, 0])? as i32 {
                0 => {
                    let code = Width::of_process().slot(message, 2);
                    let code = Width::of_process().read(code)?;
                    call_function(quit, &[code])?;
                    return Err(HResult::FAILED);
                }
                -1 => return Err(HResult::FAILED),
                _ => {}
            }
            call_function(translate, &[message])?;
            call_function(dispatch, &[message])?;
        }
        Ok(())
    }

    fn asks(&self, is_escaped: bool, keys: u64) -> Outcome {
        self.guide.call(CONTINUES, &[is_escaped.into(), keys])
    }
}

pub(crate) fn give(mime: &str, to: OwnedFd) {
    let Some(source) = here() else {
        return;
    };
    let numbers: Vec<_> = source.formats.iter().map(|format| format.number).collect();
    let bytes = render_drag(&numbers, mime, &|number| {
        let format = source
            .formats
            .iter()
            .find(|format| format.number == number)?;
        read(&source.data, format)
            .inspect_err(|error| tracing::debug!(?error, number, "failed to read data object"))
            .ok()
            .map(Arc::new)
    });
    let bytes = bytes.unwrap_or_default();
    let write = move || {
        if let Err(error) = File::from(to).write_all(&bytes) {
            tracing::debug!("reader of drag went away: {error}");
        }
    };
    if let Err(error) = spawn(Builder::new().name("rikka-nt-drag".to_owned()), write) {
        tracing::warn!("failed to answer reader of drag: {error}");
    }
}

pub(crate) fn consider(effect: u32) {
    let Some(source) = here() else {
        return;
    };
    if source.asks(false, LEFT_BUTTON) == Ok(CANCELLED) {
        cancel_drag();
        return;
    }
    if let Err(error) = source.guide.call(GIVE_FEEDBACK, &[effect.into()]) {
        tracing::debug!(?error, "source did not hear of effect");
    }
}

pub(crate) fn perform() {
    if let Some(source) = here()
        && let Err(error) = source.asks(false, 0)
    {
        tracing::debug!(?error, "source did not hear of drop");
    }
}

pub(crate) fn note_taken(effect: u32) {
    if let Some(source) = here() {
        source.progress.lock().taken = Some(effect);
    }
}

pub(crate) fn end(effect: Option<u32>) {
    let Some(source) = here() else {
        return;
    };
    if effect.is_none()
        && let Err(error) = source.asks(true, 0)
    {
        tracing::debug!(?error, "source did not hear of end");
    }
    let mut progress = source.progress.lock();
    progress.effect = effect;
    progress.is_over = true;
}
