use std::sync::Arc;

use rikka_nt_abi::memory::PAGE_SIZE;
use rikka_nt_abi::{Handle, NtStatus};

use super::arguments::{DONE, Reply};
use super::fields::Fields;
use super::sync::{deadline, wait_for};
use super::{file, room};
use crate::bytes::{half, word};
use crate::cpu::User;
use crate::files::File;
use crate::io::{BlockForm, Progress, Request, RingEntry, Target};
use crate::objects::{Deadline, Event, IoRing, Object, RingBuffer, RingShape};
use crate::process::Process;

const NEWEST_VERSION: u32 = 400;
const MOST_SUBMISSIONS: u32 = 0x1_0000;
const MOST_COMPLETIONS: u32 = 0x2_0000;
const USUAL_SUBMISSIONS: u32 = 32;
const FEWEST_SUBMISSIONS: u32 = 8;

fn ring(handle: Handle) -> Result<Arc<IoRing>, NtStatus> {
    match &*Process::current().handles.get(handle)? {
        Object::IoRing(ring) => Ok(ring.clone()),
        _ => Err(NtStatus::OBJECT_TYPE_MISMATCH),
    }
}

fn shape(version: u32, submissions: u32, completions: u32) -> Result<RingShape, NtStatus> {
    if !(1..=NEWEST_VERSION).contains(&version) {
        return Err(NtStatus::IORING_VERSION_NOT_SUPPORTED);
    }
    let submissions = match submissions {
        0 => USUAL_SUBMISSIONS,
        count if count > MOST_SUBMISSIONS => {
            return Err(NtStatus::IORING_SUBMISSION_QUEUE_TOO_BIG);
        }
        count => count.max(FEWEST_SUBMISSIONS).next_power_of_two(),
    };
    if completions > MOST_COMPLETIONS {
        return Err(NtStatus::IORING_COMPLETION_QUEUE_TOO_BIG);
    }
    Ok(RingShape {
        version,
        submissions,
        completions: completions.next_power_of_two().max(submissions * 2),
    })
}

pub(super) fn create(
    handle: User<Handle>,
    wish_len: u32,
    wish: User<[u32; 5]>,
    len: u32,
    to: User<u8>,
) -> Reply {
    const WISH_LEN: u32 = 0x14;
    const LEN: u32 = 0x30;
    const ACCESS: u32 = 1;
    if wish_len < WISH_LEN {
        return Err(NtStatus::INVALID_PARAMETER_2);
    }
    if len < LEN {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    let [version, submissions, completions, required, _advised] = wish.read()?;
    room::touch(handle.cast(), size_of::<Handle>() as u64, 1)?;
    room::touch(to, len.into(), 1)?;
    let shape = shape(version, submissions, completions)?;
    if required != 0 {
        return Err(NtStatus::IORING_REQUIRED_FLAG_NOT_SUPPORTED);
    }
    let ring = Arc::new(IoRing::new(shape)?);
    let [submission_queue, completion_queue] = ring.queues();
    let handles = &Process::current().handles;
    let given = handles.insert(Arc::new(Object::IoRing(ring)), ACCESS, false);
    let RingShape {
        version,
        submissions,
        completions,
    } = shape;
    let described = Fields::default()
        .half(version)
        .half(0)
        .half(0)
        .half(submissions)
        .half(submissions - 1)
        .half(completions)
        .half(completions - 1)
        .word(submission_queue)
        .word(completion_queue);
    to.write_all(&described.into_bytes())?;
    handle.write(given)?;
    DONE
}

pub(super) fn capabilities(len: u64, to: User<[u32; 5]>) -> Reply {
    const LEN: u64 = 0x14;
    const OPERATIONS: u32 = 9;
    const FEATURES: u32 = 2;
    if len < LEN {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write([
        NEWEST_VERSION,
        OPERATIONS,
        FEATURES,
        MOST_SUBMISSIONS,
        MOST_COMPLETIONS,
    ])?;
    DONE
}

pub(super) fn set(handle: Handle, class: u32, len: u32, from: User<Handle>) -> Reply {
    const COMPLETION_EVENT: u32 = 1;
    if class != COMPLETION_EVENT {
        return Err(NtStatus::INVALID_INFO_CLASS);
    }
    if (len as usize) < size_of::<Handle>() {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let ring = ring(handle)?;
    let event = from.read()?;
    if event.is_null() {
        ring.tell_through(None);
        return DONE;
    }
    let event = Process::current().handles.get(event);
    let event = event.map_err(|_| NtStatus::INVALID_PARAMETER_4)?;
    if event.expect::<Event>().is_err() {
        return Err(NtStatus::INVALID_PARAMETER_4);
    }
    ring.tell_through(Some(event));
    DONE
}

#[derive(Clone, Copy, Debug)]
enum FileReference {
    Handle(Handle),
    Registered(u32),
}

impl FileReference {
    fn open(self, ring: &IoRing) -> Result<Arc<Object>, NtStatus> {
        let handle = match self {
            Self::Handle(handle) => handle,
            Self::Registered(index) => {
                let known = ring.files.read().get(index as usize).copied();
                known.ok_or(NtStatus::INDEX_OUT_OF_BOUNDS)?
            }
        };
        Process::current().handles.get(handle)
    }
}

#[derive(Clone, Copy, Debug)]
enum BufferReference {
    Address(u64),
    Registered { index: u32, offset: u32 },
}

impl BufferReference {
    fn find(self, ring: &IoRing, len: u32) -> Result<u64, NtStatus> {
        let (index, offset) = match self {
            Self::Address(address) => return Ok(address),
            Self::Registered { index, offset } => (index, offset),
        };
        let known = ring.buffers.read().get(index as usize).copied();
        let buffer = known
            .ok_or(NtStatus::INDEX_OUT_OF_BOUNDS)?
            .ok_or(NtStatus::INVALID_USER_BUFFER)?;
        if u64::from(offset) + u64::from(len) > buffer.len.into() {
            return Err(NtStatus::INVALID_BUFFER_SIZE);
        }
        Ok(buffer.address + u64::from(offset))
    }
}

#[derive(Clone, Copy, Debug)]
struct Span {
    offset: i64,
    len: u32,
}

#[derive(Clone, Copy, Debug)]
struct Pages {
    list: User<u64>,
    count: u32,
}

impl Pages {
    fn check(self, len: u32) -> Result<User<u64>, NtStatus> {
        if (self.count as usize) < (len as usize).div_ceil(PAGE_SIZE) {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        Ok(self.list)
    }
}

#[derive(Clone, Copy, Debug)]
enum Way {
    Read(BufferReference),
    Write(BufferReference),
    ReadPages(Pages),
    WritePages(Pages),
}

#[derive(Clone, Copy, Debug)]
enum Operation {
    Nothing,
    Transfer {
        file: FileReference,
        way: Way,
        span: Span,
        writes_through: bool,
    },
    RegisterFiles {
        list: u64,
        count: u32,
    },
    RegisterBuffers {
        list: u64,
        count: u32,
    },
    Cancel {
        file: FileReference,
        id: u64,
    },
    Flush {
        file: FileReference,
        mode: u32,
    },
}

mod code {
    pub(super) const NOTHING: u32 = 0;
    pub(super) const READ: u32 = 1;
    pub(super) const REGISTER_FILES: u32 = 2;
    pub(super) const REGISTER_BUFFERS: u32 = 3;
    pub(super) const CANCEL: u32 = 4;
    pub(super) const WRITE: u32 = 5;
    pub(super) const FLUSH: u32 = 6;
    pub(super) const READ_PAGES: u32 = 7;
    pub(super) const WRITE_PAGES: u32 = 8;
}

#[derive(Clone, Copy, Debug)]
struct Submission([u8; 64]);

impl Submission {
    fn id(&self) -> u64 {
        word(&self.0, 8)
    }

    fn follows_all_before(&self) -> bool {
        const DRAINS: u32 = 1;
        half(&self.0, 4) & DRAINS != 0
    }

    fn operation(&self) -> Result<Operation, NtStatus> {
        const KNOWN_FLAGS: u32 = 1;
        const FILE_IS_REGISTERED: u32 = 1;
        const BUFFER_IS_REGISTERED: u32 = 2;
        const WRITES_THROUGH: u32 = 1;
        let half = |at| half(&self.0, at);
        let word = |at| word(&self.0, at);
        let (code, references, detail) = (half(0), half(0x10), half(0x14));
        let known_references = match code {
            code::READ | code::WRITE | code::FLUSH => FILE_IS_REGISTERED | BUFFER_IS_REGISTERED,
            code::REGISTER_FILES | code::REGISTER_BUFFERS if detail == 0 => 0,
            code::REGISTER_FILES | code::REGISTER_BUFFERS => {
                return Err(NtStatus::IORING_REQUIRED_FLAG_NOT_SUPPORTED);
            }
            code::CANCEL | code::READ_PAGES | code::WRITE_PAGES => FILE_IS_REGISTERED,
            _ => u32::MAX,
        };
        if half(4) & !KNOWN_FLAGS != 0 || references & !known_references != 0 {
            return Err(NtStatus::IORING_REQUIRED_FLAG_NOT_SUPPORTED);
        }
        let file = if references & FILE_IS_REGISTERED != 0 {
            FileReference::Registered(half(0x18))
        } else {
            FileReference::Handle(Handle(word(0x18)))
        };
        let buffer = if references & BUFFER_IS_REGISTERED != 0 {
            BufferReference::Registered {
                index: half(0x20),
                offset: half(0x24),
            }
        } else {
            BufferReference::Address(word(0x20))
        };
        let span = |offset_at, len_at| Span {
            offset: word(offset_at) as i64,
            len: half(len_at),
        };
        let pages = Pages {
            list: User::new(word(0x28)),
            count: half(0x20),
        };
        let transfer = |way, span| Operation::Transfer {
            file,
            way,
            span,
            writes_through: matches!(way, Way::Write(_) | Way::WritePages(_))
                && detail & WRITES_THROUGH != 0,
        };
        let (list, count) = (word(0x20), half(0x1c));
        Ok(match code {
            code::NOTHING => Operation::Nothing,
            code::READ => transfer(Way::Read(buffer), span(0x28, 0x30)),
            code::WRITE => transfer(Way::Write(buffer), span(0x28, 0x30)),
            code::READ_PAGES => transfer(Way::ReadPages(pages), span(0x30, 0x38)),
            code::WRITE_PAGES => transfer(Way::WritePages(pages), span(0x30, 0x38)),
            code::REGISTER_FILES => Operation::RegisterFiles { list, count },
            code::REGISTER_BUFFERS => Operation::RegisterBuffers { list, count },
            code::CANCEL => Operation::Cancel {
                file,
                id: word(0x20),
            },
            code::FLUSH => Operation::Flush { file, mode: detail },
            _ => return Err(NtStatus::NOT_IMPLEMENTED),
        })
    }
}

fn transfer(
    entry: RingEntry,
    file: &Arc<Object>,
    way: Way,
    span: Span,
    writes_through: bool,
) -> Result<(), NtStatus> {
    let file = file.expect::<File>()?;
    let Span { offset, len } = span;
    let to = match way {
        Way::Read(buffer) | Way::Write(buffer) => buffer.find(&entry.ring, len)?,
        Way::ReadPages(pages) | Way::WritePages(pages) => pages.check(len)?.address(),
    };
    let target = Target {
        event: Handle(0),
        routine: 0,
        context: 0,
        block: User::new(0),
        form: BlockForm::Own,
        to,
        len: len as usize,
    };
    let request = Request::for_ring(target, &file.completion, entry);
    let offset = Some(offset);
    let progress = match way {
        Way::Read(_) => file::begin_read(file, &target, offset, &request),
        Way::Write(_) => file::begin_write(file, &target, offset, &request),
        Way::ReadPages(_) => file::fill_pages(file, User::new(to), len, offset),
        Way::WritePages(_) => file::store_pages(file, User::new(to), len, offset),
    };
    let progress = match progress {
        Ok(Progress::Moved(count)) if writes_through => {
            file::flush_contents(file).map(|()| Progress::Moved(count))
        }
        progress => progress,
    };
    request.proceed(progress, file.is_synchronous());
    Ok(())
}

struct Registered {
    status: NtStatus,
    count: usize,
}

fn read_list<T>(
    list: u64,
    count: u32,
    mut read: impl FnMut(User<u32>, bool) -> Result<T, NtStatus>,
    lens: [u64; 2],
) -> (Vec<T>, NtStatus) {
    let is_narrow = Process::current().narrow.is_some();
    let len = lens[usize::from(is_narrow)];
    if count == 0 {
        let status = if list == 0 {
            NtStatus::SUCCESS
        } else {
            NtStatus::INVALID_PARAMETER
        };
        return (Vec::new(), status);
    }
    if u64::from(count) * len > u32::MAX.into() {
        return (Vec::new(), NtStatus::INTEGER_OVERFLOW);
    }
    let mut found = Vec::new();
    for index in 0..u64::from(count) {
        match read(User::new(list.wrapping_add(index * len)), is_narrow) {
            Ok(value) => found.push(value),
            Err(status) => return (found, status),
        }
    }
    (found, NtStatus::SUCCESS)
}

fn register_files(ring: &IoRing, list: u64, count: u32) -> Registered {
    let read = |at: User<u32>, is_narrow| {
        let handle = if is_narrow {
            i64::from(at.cast::<i32>().read()?) as u64
        } else {
            at.cast::<u64>().read()?
        };
        Ok(Handle(handle))
    };
    let (files, status) = read_list(list, count, read, [8, 4]);
    let count = files.len();
    if status == NtStatus::SUCCESS {
        *ring.files.write() = files;
    }
    Registered { status, count }
}

fn register_buffers(ring: &IoRing, list: u64, count: u32) -> Registered {
    let read = |at: User<u32>, is_narrow| {
        let (address, len) = if is_narrow {
            (at.read()?.into(), at.at(1).read()?)
        } else {
            (at.cast::<u64>().read()?, at.at(2).read()?)
        };
        room::touch(User::new(address), len.into(), 1)?;
        Ok((len != 0).then_some(RingBuffer { address, len }))
    };
    let (buffers, status) = read_list(list, count, read, [16, 8]);
    let count = buffers.len();
    if status == NtStatus::SUCCESS {
        *ring.buffers.write() = buffers;
    }
    Registered { status, count }
}

fn cancel(ring: &Arc<IoRing>, file: FileReference, id: u64) -> Result<(), NtStatus> {
    let object = file.open(ring)?;
    let file = object.expect::<File>()?;
    let was_any = file
        .completion
        .cancel(|request| id == 0 || request.is_of_ring(ring, id));
    if was_any {
        Ok(())
    } else {
        Err(NtStatus::NOT_FOUND)
    }
}

fn flush(ring: &IoRing, file: FileReference, mode: u32) -> Result<(), NtStatus> {
    const WITHOUT_DEVICE: u32 = 3;
    let object = file.open(ring)?;
    let file = object.expect::<File>()?;
    match mode {
        0..WITHOUT_DEVICE => file::flush_contents(file),
        WITHOUT_DEVICE => Ok(()),
        _ => Err(NtStatus::INVALID_PARAMETER),
    }
}

fn perform(ring: &Arc<IoRing>, submission: Submission) {
    let id = submission.id();
    let finish = |done: Result<(), NtStatus>| {
        ring.complete(id, done.err().unwrap_or(NtStatus::SUCCESS), 0);
    };
    let tell = |Registered { status, count }| ring.complete(id, status, count as u64);
    let operation = match submission.operation() {
        Ok(operation) => operation,
        Err(status) => return finish(Err(status)),
    };
    match operation {
        Operation::Nothing => finish(Ok(())),
        Operation::Transfer {
            file,
            way,
            span,
            writes_through,
        } => {
            let entry = RingEntry {
                ring: ring.clone(),
                id,
            };
            let begun = file
                .open(ring)
                .and_then(|file| transfer(entry, &file, way, span, writes_through));
            if begun.is_err() {
                finish(begun);
            }
        }
        Operation::RegisterFiles { list, count } => {
            ring.files.write().clear();
            tell(register_files(ring, list, count));
        }
        Operation::RegisterBuffers { list, count } => {
            ring.buffers.write().clear();
            tell(register_buffers(ring, list, count));
        }
        Operation::Cancel { file, id } => finish(cancel(ring, file, id)),
        Operation::Flush { file, mode } => finish(flush(ring, file, mode)),
    }
}

fn wait(ring: &IoRing, deadline: Deadline) -> Reply {
    let reached = [ring.is_reached().waitable()];
    let status = wait_for(&reached, false, deadline, false)?;
    if status != NtStatus::SUCCESS && !ring.abandon_wait() {
        return wait_for(&reached, false, Deadline::Never, false);
    }
    Ok(status)
}

pub(super) fn submit(handle: Handle, flags: u32, wanted: u32, timeout: User<i64>) -> Reply {
    const REQUIRED_FLAGS: u32 = 0xffff;
    if flags & REQUIRED_FLAGS != 0 {
        return Err(NtStatus::IORING_REQUIRED_FLAG_NOT_SUPPORTED);
    }
    let deadline = if wanted == 0 {
        Deadline::Never
    } else {
        deadline(timeout)?
    };
    let ring = ring(handle)?;
    if !ring.is_of_current_process() {
        return Err(NtStatus::INVALID_HANDLE);
    }
    let _submitting = ring.begin_submitting()?;
    let (head, count) = ring.waiting_submissions()?;
    let mut waits = if wanted == 0 {
        ring.check_room_for(count)?;
        false
    } else {
        let wanted = (wanted != u32::MAX).then_some(wanted);
        ring.plan_wait(count, wanted, false)?
    };
    let mut has_drained = false;
    for index in 0..count {
        let submission = Submission(ring.take_submission(head.wrapping_add(index))?);
        if submission.follows_all_before() {
            if ring.plan_wait(0, None, true)? {
                wait(&ring, Deadline::Never)?;
            }
            has_drained = true;
        }
        ring.note_submitted();
        perform(&ring, submission);
    }
    if waits && has_drained {
        let wanted = (wanted != u32::MAX).then_some(wanted);
        waits = ring.plan_wait(0, wanted, true)?;
    }
    if waits { wait(&ring, deadline) } else { DONE }
}
