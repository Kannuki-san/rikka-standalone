use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_journal::{Change, Journal, Query, Refusal};
use rikka_nt_shared::{Mutex, Private};
use rustix::fs::AtFlags;

use super::Attributes;
use crate::io::{Progress, Request};
use crate::session::Session;
use crate::shared_data::system_time;

pub(crate) mod code {
    pub(crate) const CREATE: u32 = 0x9_00e7;
    pub(crate) const READ: u32 = 0x9_00bb;
    pub(crate) const QUERY: u32 = 0x9_00f4;
}

const NOT_ACTIVE: NtStatus = NtStatus(0xc000_02b8);

#[derive(Debug)]
struct State {
    journal: Journal,
    readers: Vec<(Arc<Request>, Query)>,
}

#[derive(Debug, Default)]
pub(crate) struct ChangeJournal {
    is_active: AtomicBool,
    state: Mutex<Option<State>>,
}

#[derive(Debug)]
pub(crate) struct Subject {
    file: u64,
    folder: u64,
    attributes: u32,
    name: String,
}

impl Subject {
    fn change(&self, reason: u32) -> Change<'_> {
        Change {
            file: self.file,
            folder: self.folder,
            time: system_time() as u64,
            reason,
            attributes: self.attributes,
            name: &self.name,
        }
    }
}

fn refused(refusal: Refusal) -> NtStatus {
    const FORGOTTEN: NtStatus = NtStatus(0xc000_02cf);
    match refusal {
        Refusal::Invalid => NtStatus::INVALID_PARAMETER,
        Refusal::Forgotten => FORGOTTEN,
        Refusal::NoRoom => NtStatus::BUFFER_TOO_SMALL,
    }
}

impl State {
    fn answer(&self, query: &Query, room: usize) -> Option<Result<Vec<u8>, NtStatus>> {
        let answer = self.journal.read(query, room).map_err(refused);
        let has_none = answer
            .as_ref()
            .is_ok_and(|bytes| bytes.len() == size_of::<u64>());
        (!has_none || !query.waits()).then_some(answer)
    }
}

impl ChangeJournal {
    pub(crate) fn subject(&self, path: &Path) -> Option<Subject> {
        if !self.is_active.load(Ordering::Acquire) {
            return None;
        }
        let folder = path.parent()?;
        if !folder.starts_with(Session::current().volume.root()) {
            return None;
        }
        let known = Attributes::of_path(path).ok()?;
        let folder = rustix::fs::statat(rustix::fs::CWD, folder, AtFlags::empty()).ok()?;
        Some(Subject {
            file: known.index,
            folder: folder.st_ino,
            attributes: known.flags,
            name: path.file_name()?.to_string_lossy().into_owned(),
        })
    }

    pub(crate) fn note(&self, subject: Option<&Subject>, reason: u32) {
        let Some(subject) = subject else {
            return;
        };
        let _shared = Private::leave();
        let mut state = self.state.lock();
        let Some(state) = &mut *state else {
            return;
        };
        state.journal.add(&subject.change(reason));
        let readers = std::mem::take(&mut state.readers);
        for (request, query) in readers {
            match state.answer(&query, request.capacity()) {
                None if request.is_pending() => state.readers.push((request, query)),
                None => {}
                Some(answer) if request.claim() => match answer {
                    Ok(bytes) => request.complete(NtStatus::SUCCESS, &bytes),
                    Err(status) => request.complete(status, &[]),
                },
                Some(_) => {}
            }
        }
    }

    pub(crate) fn note_path(&self, path: &Path, reason: u32) {
        self.note(self.subject(path).as_ref(), reason);
    }

    fn create(&self) {
        const MOST: u64 = 4 << 20;
        let _shared = Private::leave();
        let mut state = self.state.lock();
        state.get_or_insert_with(|| State {
            journal: Journal::new(system_time() as u64, MOST),
            readers: Vec::new(),
        });
        self.is_active.store(true, Ordering::Release);
    }

    pub(crate) fn describe(&self, room: usize) -> Result<Vec<u8>, NtStatus> {
        let state = self.state.lock();
        let state = state.as_ref().ok_or(NOT_ACTIVE)?;
        let described = state.journal.describe(room);
        described.ok_or(NtStatus::BUFFER_TOO_SMALL)
    }

    pub(crate) fn tell(&self, path: &Path) -> Result<Vec<u8>, NtStatus> {
        let subject = self.subject(path).ok_or(NOT_ACTIVE)?;
        let state = self.state.lock();
        let state = state.as_ref().ok_or(NOT_ACTIVE)?;
        Ok(state.journal.tell(&subject.change(0)))
    }

    fn read(&self, input: &[u8], request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let query = Query::read(input).map_err(refused)?;
        let _shared = Private::leave();
        let mut state = self.state.lock();
        let state = state.as_mut().ok_or(NOT_ACTIVE)?;
        if let Some(answer) = state.answer(&query, request.capacity()) {
            return answer.map(Progress::done);
        }
        request.defer();
        state.readers.push((request.clone(), query));
        Ok(Progress::Pending)
    }

    pub(crate) fn control(
        &self,
        code: u32,
        input: &[u8],
        request: &Arc<Request>,
    ) -> Option<Result<Progress, NtStatus>> {
        Some(match code {
            code::CREATE => {
                self.create();
                Ok(Progress::done(Vec::new()))
            }
            code::QUERY => self.describe(request.capacity()).map(Progress::done),
            code::READ => self.read(input, request),
            _ => return None,
        })
    }
}
