use std::ops::Range;
use std::path::Path;
use std::sync::atomic::Ordering;

use rikka_nt_abi::NtStatus;
use rikka_nt_machine::Machine;
use rikka_nt_ring0_abi::{
    Flat, Notice, NoticeKind, OrderKind, SECTION_MAJOR, registry_deed, wanted_file,
};

use super::{Drivers, current, host, pages};
use crate::files::File;
use crate::process::Process;
use crate::session::Session;
use crate::text::to_utf16_bytes;
use crate::thread::current_thread_id;

const OPENS: u64 = 1;
const DUPLICATES: u64 = 2;

struct News {
    kind: NoticeKind,
    subject: [u64; 6],
    texts: [String; 2],
    data: Vec<u8>,
}

impl News {
    fn new(kind: NoticeKind, subject: &[u64]) -> Self {
        let mut whole = [0; 6];
        whole[..subject.len()].copy_from_slice(subject);
        Self {
            kind,
            subject: whole,
            texts: Default::default(),
            data: Vec::new(),
        }
    }

    fn named(self, first: &str, second: &str) -> Self {
        let texts = [first.to_owned(), second.to_owned()];
        Self { texts, ..self }
    }

    fn send(&self, machine: &Machine, process: u64, thread: u64) -> Result<u64, NtStatus> {
        let head = size_of::<Notice>();
        let texts = self.texts.each_ref().map(|text| to_utf16_bytes(text));
        let mut len = head;
        let ats = texts.each_ref().map(|text| {
            let at = len;
            len = (len + text.len() + 2).next_multiple_of(8);
            at
        });
        let data_at = len;
        let place = machine.take(len + self.data.len()).map_err(host::failed)?;
        let text_at = |index: usize| [place + ats[index] as u64, texts[index].len() as u64];
        let notice = Notice {
            kind: self.kind as u64,
            process,
            thread,
            subject: self.subject,
            texts: [text_at(0), text_at(1)],
            data: place + data_at as u64,
        };
        let mut told = vec![0; len];
        told[..head].copy_from_slice(notice.as_bytes());
        for (at, text) in ats.iter().zip(&texts) {
            told[*at..][..text.len()].copy_from_slice(text);
        }
        told.extend(&self.data);
        let sent = machine
            .write(place, &told)
            .and_then(|()| machine.order(OrderKind::Tell, [place, 0, 0]));
        machine.give_back(place);
        sent.map_err(host::failed)?.map_err(super::device::refused)
    }
}

impl Drivers {
    fn wants(&self, kind: NoticeKind) -> bool {
        use std::sync::atomic::Ordering::Acquire;
        self.wanted.load(Acquire) & kind.bit() != 0
    }

    fn tell(&self, news: News) -> Option<u64> {
        let host = self.running()?;
        if host.is_current() {
            return None;
        }
        let process = Process::current().id().into();
        let thread = current_thread_id().into();
        let told =
            host.within(move |_| host::with_machine(|machine| news.send(machine, process, thread)));
        told.inspect_err(|status| tracing::warn!(%status, "failed to tell drivers"))
            .ok()
    }

    fn tell_of_end(&self, news: News) {
        let Some(host) = self.running().filter(|host| !host.is_current()) else {
            return;
        };
        let _ = host.within(move |_| {
            host::with_machine(|machine| {
                let told = news.send(machine, 0, 0);
                if news.kind == NoticeKind::ProcessEnds {
                    let everything = 0..u64::MAX;
                    pages::forget(machine, news.subject[0] as u32, &everything);
                }
                told
            })
        });
    }
}

fn status_of(answer: Option<u64>) -> Result<(), NtStatus> {
    const FAILURE: u32 = 0x8000_0000;
    match answer {
        Some(status) if status as u32 & FAILURE != 0 => Err(NtStatus(status as u32)),
        _ => Ok(()),
    }
}

pub(crate) fn wants_processes() -> bool {
    current().wants(NoticeKind::ProcessBegins)
}

pub(crate) fn process_begins(process: &Process, command_line: &str) -> Result<(), NtStatus> {
    let subject = [process.id().into(), process.parent.into()];
    let image = path_of(process.program.path());
    let news = News::new(NoticeKind::ProcessBegins, &subject).named(&image, command_line);
    status_of(current().tell(news))
}

pub(crate) fn process_ends(process: &Process) {
    let subject = [process.id().into(), process.exit_status().into()];
    current().tell_of_end(News::new(NoticeKind::ProcessEnds, &subject));
}

pub(crate) fn wants_threads() -> bool {
    current().wants(NoticeKind::ThreadBegins)
}

pub(crate) fn thread_begins(process: u32, thread: u32) {
    let subject = [process.into(), thread.into()];
    current().tell(News::new(NoticeKind::ThreadBegins, &subject));
}

pub(crate) fn thread_ends(process: u32, thread: u32, status: u32) {
    let subject = [process.into(), thread.into(), status.into()];
    current().tell_of_end(News::new(NoticeKind::ThreadEnds, &subject));
}

pub(crate) fn system_ends() {
    let drivers = current();
    if drivers.wants(NoticeKind::SystemEnds) {
        drivers.tell_of_end(News::new(NoticeKind::SystemEnds, &[]));
    }
}

pub(super) fn power_changed() {
    let news = News::new(NoticeKind::PowerChanged, &[]);
    let told = host::with_machine(|machine| news.send(machine, 0, 0));
    if let Err(status) = told {
        tracing::warn!(%status, "failed to tell drivers of the power supply");
    }
}

fn path_of(path: &Path) -> String {
    Session::current().device_path(path)
}

pub(crate) fn image_mapped(path: &Path, base: u64, len: u64) {
    if !current().wants(NoticeKind::ImageMapped) {
        return;
    }
    let subject = [Process::current().id().into(), base, len];
    let news = News::new(NoticeKind::ImageMapped, &subject);
    current().tell(news.named(&path_of(path), ""));
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Subject<'a> {
    Process(&'a Process),
    Thread(u32),
}

impl Subject<'_> {
    fn words(self) -> [u64; 2] {
        match self {
            Self::Process(process) => [0, process.id().into()],
            Self::Thread(id) => [1, id.into()],
        }
    }
}

fn asked(operation: u64, subject: Subject<'_>, access: u32, owners: [u32; 2]) -> u32 {
    let drivers = current();
    if !drivers.wants(NoticeKind::HandleAsked) {
        return access;
    }
    let [kind, id] = subject.words();
    let [from, to] = owners.map(u64::from);
    let subject = [operation, kind, id, access.into(), from, to];
    let left = drivers.tell(News::new(NoticeKind::HandleAsked, &subject));
    let left = left.map_or(access, |left| left as u32);
    let subject = [operation, kind, id, left.into()];
    drivers.tell(News::new(NoticeKind::HandleMade, &subject));
    left
}

pub(crate) fn handle_opened(subject: Subject<'_>, access: u32) -> u32 {
    let own = Process::current().id();
    asked(OPENS, subject, access, [own; 2])
}

pub(crate) fn handle_duplicated(subject: Subject<'_>, access: u32, owners: [u32; 2]) -> u32 {
    asked(DUPLICATES, subject, access, owners)
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum KeyDeed<'a> {
    Delete,
    SetValue { kind: u32, data: &'a [u8] },
    DeleteValue,
    Rename,
    EnumerateKeys { class: u32, room: u32 },
    EnumerateValues { class: u32, room: u32 },
    Query { class: u32 },
    QueryValue { class: u32, room: u32 },
    Create { access: u32 },
    Open { access: u32 },
}

pub(crate) fn key_asked(key: &str, name: &str, deed: KeyDeed<'_>) -> Result<(), NtStatus> {
    let drivers = current();
    if !drivers.wants(NoticeKind::Registry) {
        return Ok(());
    }
    let (class, kind, len, data) = match deed {
        KeyDeed::Delete => (registry_deed::DELETE_KEY, 0, 0, &[][..]),
        KeyDeed::SetValue { kind, data } => {
            (registry_deed::SET_VALUE, kind, data.len() as u32, data)
        }
        KeyDeed::DeleteValue => (registry_deed::DELETE_VALUE, 0, 0, &[][..]),
        KeyDeed::Rename => (registry_deed::RENAME_KEY, 0, 0, &[][..]),
        KeyDeed::EnumerateKeys { class, room } => {
            (registry_deed::ENUMERATE_KEY, class, room, &[][..])
        }
        KeyDeed::EnumerateValues { class, room } => {
            (registry_deed::ENUMERATE_VALUE, class, room, &[][..])
        }
        KeyDeed::Query { class } => (registry_deed::QUERY_KEY, class, 0, &[][..]),
        KeyDeed::QueryValue { class, room } => (registry_deed::QUERY_VALUE, class, room, &[][..]),
        KeyDeed::Create { access } => (registry_deed::CREATE_KEY, 0, access, &[][..]),
        KeyDeed::Open { access } => (registry_deed::OPEN_KEY, 0, access, &[][..]),
    };
    let subject = [class, kind.into(), len.into()];
    let mut news = News::new(NoticeKind::Registry, &subject).named(key, name);
    news.data = data.to_vec();
    status_of(drivers.tell(news))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FileWish {
    pub(crate) access: u32,
    pub(crate) sharing: u32,
    pub(crate) disposition: u32,
    pub(crate) options: u32,
    pub(crate) attributes: u32,
}

fn has_address(answer: u64) -> bool {
    const FIRST: u64 = 0xffff_8000_0000_0000;
    answer >= FIRST
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FileDeed<'a> {
    Read { to: u64, len: u64, offset: u64 },
    Write { from: u64, len: u64, offset: u64 },
    Change { class: u32, data: &'a [u8] },
    List { to: u64, len: u64, class: u32 },
    Map { protection: u32 },
}

impl FileDeed<'_> {
    fn major(self) -> u64 {
        match self {
            Self::Read { .. } => 3,
            Self::Write { .. } => 4,
            Self::Change { .. } => 6,
            Self::List { .. } => 12,
            Self::Map { .. } => SECTION_MAJOR,
        }
    }

    fn bit(self) -> u64 {
        match self.major() {
            SECTION_MAJOR => wanted_file::SECTIONS,
            major => 1 << (major + u64::from(wanted_file::MAJOR_SHIFT)),
        }
    }
}

pub(crate) fn file_used(file: &File, deed: FileDeed<'_>) -> Result<(), NtStatus> {
    let known = file.known_to_filters.load(Ordering::Acquire);
    let drivers = current();
    if known == 0 || drivers.wanted.load(Ordering::Acquire) & deed.bit() == 0 {
        return Ok(());
    }
    let (len, class, offset, buffer, data) = match deed {
        FileDeed::Read { to, len, offset } => (len, 0, offset, to, &[][..]),
        FileDeed::Write { from, len, offset } => (len, 0, offset, from, &[][..]),
        FileDeed::Change { class, data } => (data.len() as u64, class, 0, 0, data),
        FileDeed::List { to, len, class } => (len, class, 0, to, &[][..]),
        FileDeed::Map { protection } => (0, protection, 0, 0, &[][..]),
    };
    let subject = [known, deed.major(), len, class.into(), offset, buffer];
    let mut news = News::new(NoticeKind::FileUsed, &subject);
    news.data = data.to_vec();
    status_of(drivers.tell(news))
}

pub(crate) fn file_closed(known: u64) {
    current().tell(News::new(NoticeKind::FileClosed, &[known]));
}

pub(crate) fn file_asked(path: &Path, wish: FileWish) -> Result<u64, NtStatus> {
    const DISPOSITION_SHIFT: u32 = 24;
    const OPTIONS: u32 = 0x00ff_ffff;
    let drivers = current();
    if !drivers.wants(NoticeKind::FileAsked) {
        return Ok(0);
    }
    let options = wish.options & OPTIONS | wish.disposition << DISPOSITION_SHIFT;
    let subject = [wish.access, wish.sharing, options, wish.attributes].map(u64::from);
    let news = News::new(NoticeKind::FileAsked, &subject);
    match drivers.tell(news.named(&path_of(path), "")) {
        Some(known) if has_address(known) => Ok(known),
        answer => status_of(answer).map(|()| 0),
    }
}

pub(crate) fn forget_pages(range: &Range<usize>, is_gone: bool) {
    let Some(host) = current().running() else {
        return;
    };
    let id = Process::current().id();
    let range = range.start as u64..range.end as u64;
    let _ = host.within(move |_| {
        host::with_machine(|machine| {
            let given = [id.into(), range.start, range.end - range.start];
            let forgotten = machine.order(OrderKind::ForgetPages, given);
            if is_gone {
                pages::forget(machine, id, &range);
            }
            forgotten.map(drop).map_err(host::failed)
        })
    });
}
