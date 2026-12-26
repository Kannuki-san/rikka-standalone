use std::sync::Arc;

use rikka_nt_com::{
    Class, Guid, HResult, Held, Interface, Made, Outcome, Scratch, status_of, this,
};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width, call_function, library_import};
use rikka_nt_shared::Mutex;
use rikka_nt_win32k::{Composition, Field, show_caret};

use crate::library::{NAME, TASK_FREE};
use crate::names::{
    ATTRIBUTE_PROPERTY, CONTEXT_COMPOSITION, INPUT_SCOPE, INPUT_SCOPE_PROPERTY, INSERT_AT_SELECTION,
};
use crate::service::{Service, value_of};

const SESSION: Interface = Interface {
    id: Guid::new("aa80e803-2021-11d2-93e0-0060b067b86e"),
    extends: &[],
    methods: || function_table! { DoEditSession => run, }.to_vec(),
};

const REQUEST_SESSION: usize = 3;
const GET_SELECTION: usize = 5;
const SET_SELECTION: usize = 6;
const GET_VIEW: usize = 9;
const GET_PROPERTY: usize = 12;
const APP_PROPERTY: usize = 13;
const GET_TEXT: usize = 3;
const SET_TEXT: usize = 4;
const MOVE_START: usize = 8;
const MOVE_END: usize = 9;
const END_AT_RANGE: usize = 11;
const COLLAPSE: usize = 15;
const COPY: usize = 23;
const INSERT_TEXT: usize = 3;
const START_COMPOSITION: usize = 3;
const RANGE_OF_COMPOSITION: usize = 3;
const END_COMPOSITION: usize = 6;
const EXTENT_OF_TEXT: usize = 4;
const SET_VALUE: usize = 9;
const PROPERTY_VALUE: usize = 5;
const INPUT_SCOPES: usize = 3;

const AT_START: u64 = 0;
const AT_END: u64 = 1;

#[derive(Debug)]
pub(crate) enum Purpose {
    Write(Vec<Composition>),
    Look,
}

#[derive(Debug)]
struct Session {
    service: Arc<Service>,
    context: Arc<Held>,
    purpose: Mutex<Option<Purpose>>,
}

impl Class for Session {
    const INTERFACES: &'static [&'static Interface] = &[&SESSION];
}

pub(crate) fn request(service: &Arc<Service>, context: &Arc<Held>, purpose: Purpose) -> Outcome {
    const READ: u64 = 2;
    const READ_AND_WRITE: u64 = 6;
    let access = match purpose {
        Purpose::Write(_) => READ_AND_WRITE,
        Purpose::Look => READ,
    };
    let session = Made::new(Arc::new(Session {
        service: service.clone(),
        context: context.clone(),
        purpose: Mutex::new(Some(purpose)),
    }))?;
    let scratch = Scratch::new()?;
    let result = scratch.put(&[0; 4])?;
    let arguments = [service.client.into(), session.interface(0), access, result];
    context.call(REQUEST_SESSION, &arguments)
}

fn run(session: u64, cookie: u32) -> u32 {
    let done = || {
        let session = this::<Session>(session)?;
        let editor = Editor {
            service: &session.service,
            context: &session.context,
            cookie: cookie.into(),
        };
        let purpose = session.purpose.lock().take();
        match purpose {
            Some(Purpose::Write(compositions)) => {
                for composition in compositions {
                    editor.write(&composition)?;
                }
                editor.look()
            }
            Some(Purpose::Look) => editor.look(),
            None => Ok(HResult::OK),
        }
    };
    status_of(done().inspect_err(|error| tracing::debug!(?error, "failed to edit text")))
}

struct Editor<'a> {
    service: &'a Arc<Service>,
    context: &'a Held,
    cookie: u64,
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

impl Editor<'_> {
    fn write(&self, composition: &Composition) -> Outcome {
        let Composition {
            removed,
            committed,
            open,
            chosen,
        } = composition;
        if *removed != (0, 0) {
            self.remove(*removed)?;
        }
        if !committed.is_empty() {
            let range = self.begin()?;
            self.set_text(&range, committed)?;
            range.call(COLLAPSE, &[self.cookie, AT_END])?;
            self.select(&range)?;
            self.end()?;
        }
        if !open.is_empty() {
            let range = self.begin()?;
            self.set_text(&range, open)?;
            self.decorate(&range, open, *chosen)?;
            let at = chosen.map_or(open.len(), |(_, end)| end);
            let caret = self.part(&range, open, (at, at))?;
            self.select(&caret)?;
        } else if let Some(range) = self.open_range()? {
            if committed.is_empty() {
                self.set_text(&range, "")?;
            }
            self.end()?;
        }
        Ok(HResult::OK)
    }

    fn open_range(&self) -> Outcome<Option<Held>> {
        let open = self.service.composition();
        open.map(|open| open.get(RANGE_OF_COMPOSITION, &[]))
            .transpose()
    }

    fn begin(&self) -> Outcome<Held> {
        const ONLY_ASKS: u64 = 2;
        if let Some(range) = self.open_range()? {
            return Ok(range);
        }
        let inserter = self.context.query(&INSERT_AT_SELECTION)?;
        let range = inserter.get(INSERT_TEXT, &[self.cookie, ONLY_ASKS, 0, 0])?;
        let compositions = self.context.query(&CONTEXT_COMPOSITION)?;
        let sink = self.service.composition_sink()?;
        let made = compositions.get(
            START_COMPOSITION,
            &[self.cookie, range.address(), sink.address()],
        )?;
        let range = made.get(RANGE_OF_COMPOSITION, &[])?;
        self.service.set_composition(Some(Arc::new(made)));
        Ok(range)
    }

    fn end(&self) -> Outcome {
        match self.service.set_composition(None) {
            Some(open) => open.call(END_COMPOSITION, &[self.cookie]),
            None => Ok(HResult::OK),
        }
    }

    fn set_text(&self, range: &Held, text: &str) -> Outcome {
        const ROOM: usize = Scratch::LEN / size_of::<u16>();
        let units = units(text);
        let scratch = Scratch::new()?;
        let put = |range: &Held, part: &[u16]| {
            scratch.slot::<u16>(0).write_all(part)?;
            let at = scratch.slot::<u16>(0).address();
            range.call(SET_TEXT, &[self.cookie, 0, at, part.len() as u64])
        };
        let (first, rest) = units.split_at(units.len().min(ROOM));
        put(range, first)?;
        for part in rest.chunks(ROOM) {
            let tail = range.get(COPY, &[])?;
            tail.call(COLLAPSE, &[self.cookie, AT_END])?;
            put(&tail, part)?;
            range.call(END_AT_RANGE, &[self.cookie, tail.address(), AT_END])?;
        }
        Ok(HResult::OK)
    }

    fn shift(&self, range: &Held, method: usize, count: i32) -> Outcome {
        let scratch = Scratch::new()?;
        let moved = scratch.put(&[0; 4])?;
        let count = u64::from(count as u32);
        range.call(method, &[self.cookie, count, moved, 0])
    }

    fn part(&self, range: &Held, text: &str, (start, end): (usize, usize)) -> Outcome<Held> {
        let before = |at: usize| text.get(..at).map_or(0, |text| units(text).len() as i32);
        let part = range.get(COPY, &[])?;
        part.call(COLLAPSE, &[self.cookie, AT_START])?;
        self.shift(&part, MOVE_END, before(end))?;
        self.shift(&part, MOVE_START, before(start))?;
        Ok(part)
    }

    fn select(&self, range: &Held) -> Outcome {
        let mut selection = Vec::new();
        Width::of_process().append(&mut selection, range.address());
        selection.extend([0; 8]);
        let scratch = Scratch::new()?;
        let at = scratch.put(&selection)?;
        self.context.call(SET_SELECTION, &[self.cookie, 1, at])
    }

    fn selected(&self) -> Outcome<Held> {
        const FIRST: u64 = 0;
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 32])?;
        let count = at + 24;
        self.context
            .call(GET_SELECTION, &[self.cookie, FIRST, 1, at, count])?;
        Held::adopt(Width::of_process().read(at)?)
    }

    fn decorate(&self, range: &Held, text: &str, chosen: Option<(usize, usize)>) -> Outcome {
        let scratch = Scratch::new()?;
        let property = scratch.put(&ATTRIBUTE_PROPERTY.0)?;
        let property = self.context.get(GET_PROPERTY, &[property])?;
        let set = |range: &Held, place: usize| {
            const NUMBER: u64 = 3;
            let atom = self.service.attributes[place];
            let mut value = NUMBER.to_le_bytes().to_vec();
            value.extend(u64::from(atom).to_le_bytes());
            value.extend([0; 8]);
            let scratch = Scratch::new()?;
            let value = scratch.put(&value)?;
            property.call(SET_VALUE, &[self.cookie, range.address(), value])
        };
        set(range, 0)?;
        match chosen {
            Some((start, end)) if start < end => set(&self.part(range, text, (start, end))?, 1),
            _ => Ok(HResult::OK),
        }
    }

    fn remove(&self, (before, after): (u32, u32)) -> Outcome {
        let range = self.selected()?;
        let sides = [
            (before, AT_START, MOVE_START, -1),
            (after, AT_END, MOVE_END, 1),
        ];
        for (bytes, edge, method, direction) in sides {
            if bytes == 0 {
                continue;
            }
            let side = range.get(COPY, &[])?;
            side.call(COLLAPSE, &[self.cookie, edge])?;
            self.shift(&side, method, direction * bytes as i32)?;
            let mut text = self.text(&side)?.chars().collect::<Vec<_>>();
            if direction < 0 {
                text.reverse();
            }
            let mut left = bytes as usize;
            let fits = text.into_iter().take_while(|letter| {
                let is_wanted = left >= letter.len_utf8();
                left = left.saturating_sub(letter.len_utf8());
                is_wanted
            });
            let count: usize = fits.map(char::len_utf16).sum();
            self.shift(&range, method, direction * count as i32)?;
        }
        self.set_text(&range, "")
    }

    fn text(&self, range: &Held) -> Outcome<String> {
        const ROOM: usize = Scratch::LEN / size_of::<u16>() - 2;
        let scratch = Scratch::new()?;
        let count = scratch.put(&[0; 4])?;
        let at = scratch.slot::<u16>(2);
        range.call(
            GET_TEXT,
            &[self.cookie, 0, at.address(), ROOM as u64, count],
        )?;
        let count = User::<u32>::new(count).read()?;
        Ok(String::from_utf16_lossy(
            &at.read_all((count as usize).min(ROOM))?,
        ))
    }

    fn look(&self) -> Outcome {
        let range = match self.open_range()? {
            Some(range) => range,
            None => self.selected()?,
        };
        self.service.describe(Field {
            is_secret: self.is_secret(&range).unwrap_or_default(),
        });
        let view = self.context.get(GET_VIEW, &[])?;
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 20])?;
        view.call(EXTENT_OF_TEXT, &[self.cookie, range.address(), at, at + 16])?;
        show_caret(User::new(at).read()?);
        Ok(HResult::OK)
    }

    fn is_secret(&self, range: &Held) -> Outcome<bool> {
        const OBJECT: u16 = 13;
        const MOST: usize = 64;
        const SECRETS: [u32; 5] = [31, 63, 64, 65, 66];
        let scratch = Scratch::new()?;
        let property = scratch.put(&INPUT_SCOPE_PROPERTY.0)?;
        let property = self.context.get(APP_PROPERTY, &[property])?;
        let (kind, scope) = value_of(&property, PROPERTY_VALUE, &[self.cookie, range.address()])?;
        if kind != OBJECT || scope == 0 {
            return Ok(false);
        }
        let scope = Held::adopt(scope)?.query(&INPUT_SCOPE)?;
        let at = scratch.put(&[0; 16])?;
        let count = at + 8;
        scope.call(INPUT_SCOPES, &[at, count])?;
        let list = Width::of_process().read(at)?;
        let count = User::<u32>::new(count).read()? as usize;
        let scopes = User::<u32>::new(list).read_all(count.min(MOST));
        if let Some(free) = library_import(NAME, TASK_FREE) {
            call_function(free, &[list])?;
        }
        Ok(scopes?.iter().any(|scope| SECRETS.contains(scope)))
    }
}
