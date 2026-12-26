use rikka_nt_com::{Guid, HResult, Outcome, Scratch};
use rikka_nt_kernel::subsystem::{User, Width};
use rikka_nt_shared::Mutex;

use super::memory::create;
use super::result::WRONG_STATE;
use crate::kinds::Kind;
use crate::media::Held;

const MEMORY_INPUT: Guid = Guid::new("56a8689d-0ad4-11ce-b03a-0020af0ba770");
const ALLOCATOR_CLASS: Guid = Guid::new("1e651cc0-b199-11d0-8212-00c04fc32c45");
const ALLOCATOR: Guid = Guid::new("56a8689c-0ad4-11ce-b03a-0020af0ba770");

pub(super) mod pin {
    pub(crate) const RECEIVE_CONNECTION: usize = 4;
    pub(crate) const DISCONNECT: usize = 5;
    pub(crate) const QUERY_ACCEPT: usize = 11;
    pub(crate) const END_OF_STREAM: usize = 14;
    pub(crate) const BEGIN_FLUSH: usize = 15;
    pub(crate) const END_FLUSH: usize = 16;
}

const GET_ALLOCATOR: usize = 3;
const NOTIFY_ALLOCATOR: usize = 4;
const GET_REQUIREMENTS: usize = 5;
const RECEIVE: usize = 6;
const SET_PROPERTIES: usize = 3;
const COMMIT: usize = 5;
const DECOMMIT: usize = 6;
const GET_BUFFER: usize = 7;
const GET_POINTER: usize = 3;
const GET_SIZE: usize = 4;
const GET_TIME: usize = 5;
const SET_TIME: usize = 6;
const SET_SYNC_POINT: usize = 8;
const SET_PREROLL: usize = 10;
const GET_LEN: usize = 11;
const SET_LEN: usize = 12;
const GET_KIND: usize = 13;
const SET_KIND: usize = 14;
const SET_GAP: usize = 16;

#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    pub(super) count: u32,
    pub(super) len: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Mark {
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) is_sync_point: bool,
    pub(super) is_gap: bool,
    pub(super) is_preroll: bool,
}

#[derive(Debug)]
pub(super) struct Link {
    pub(super) pin: Held,
    memory: Held,
    allocator: Held,
    kind: Mutex<Kind>,
}

#[derive(Debug)]
pub(super) struct Sample(Held);

fn new_allocator() -> Outcome<Held> {
    create(&ALLOCATOR_CLASS, &ALLOCATOR)
}

pub(super) fn give_allocator(to: User<u64>) -> Outcome {
    new_allocator()?.give(to)
}

impl Link {
    pub(super) fn new(pin: Held, kind: Kind, room: Room) -> Outcome<Self> {
        let memory = pin.query(&MEMORY_INPUT)?;
        let scratch = Scratch::new()?;
        let wanted = scratch.put(&[0; 32])?;
        let given = wanted + 16;
        let [count, len, alignment, prefix]: [u32; 4] =
            match memory.tell(GET_REQUIREMENTS, &[wanted]) {
                Ok(0) => User::new(wanted).read()?,
                _ => [0; 4],
            };
        let properties = [
            room.count.max(count),
            room.len.max(len),
            alignment.max(1),
            prefix,
        ];
        User::new(wanted).write_all(&properties)?;
        let agree = |allocator: Held| -> Outcome<Held> {
            const WRITES_TOO: u64 = 0;
            allocator.call(SET_PROPERTIES, &[wanted, given])?;
            let [_, len]: [u32; 2] = User::new(given).read()?;
            if len < room.len {
                return Err(HResult::FAILED);
            }
            memory.call(NOTIFY_ALLOCATOR, &[allocator.address(), WRITES_TOO])?;
            Ok(allocator)
        };
        let own = memory.get(GET_ALLOCATOR).and_then(agree);
        let allocator = own.or_else(|_| agree(new_allocator()?))?;
        Ok(Self {
            pin,
            memory,
            allocator,
            kind: Mutex::new(kind),
        })
    }

    pub(super) fn kind(&self) -> Kind {
        self.kind.lock().clone()
    }

    pub(super) fn commit(&self) -> Outcome {
        self.allocator.call(COMMIT, &[])
    }

    pub(super) fn decommit(&self) {
        self.tell(&self.allocator, DECOMMIT);
    }

    pub(super) fn take(&self) -> Outcome<Sample> {
        let sample = Sample(
            self.allocator
                .get_with(GET_BUFFER, |to| vec![to, 0, 0, 0])
                .map_err(|_| WRONG_STATE)?,
        );
        let wanted = {
            let scratch = Scratch::new()?;
            let at = scratch.put(&[0; 8])?;
            sample.0.call(GET_KIND, &[at])?;
            Width::of_process().read(at)?
        };
        if wanted != 0 {
            *self.kind.lock() = Kind::take(wanted)?;
        }
        Ok(sample)
    }

    pub(super) fn change(&self, sample: &Sample, kind: Kind) -> Outcome<()> {
        let (_scratch, at) = kind.lent()?;
        if self.pin.call(pin::QUERY_ACCEPT, &[at])? != HResult::OK {
            return Err(super::result::TYPE_NOT_ACCEPTED);
        }
        sample.0.call(SET_KIND, &[at])?;
        *self.kind.lock() = kind;
        Ok(())
    }

    pub(super) fn send(&self, sample: &Sample) -> bool {
        self.memory.call(RECEIVE, &[sample.0.address()]) == Ok(HResult::OK)
    }

    pub(super) fn end_stream(&self) {
        self.tell(&self.pin, pin::END_OF_STREAM);
    }

    pub(super) fn begin_flush(&self) {
        self.tell(&self.pin, pin::BEGIN_FLUSH);
    }

    pub(super) fn end_flush(&self) {
        self.tell(&self.pin, pin::END_FLUSH);
    }

    fn tell(&self, object: &Held, method: usize) {
        if let Err(error) = object.call(method, &[]) {
            tracing::debug!(?error, method, "next filter refuses");
        }
    }
}

impl Sample {
    pub(super) fn new(address: u64) -> Outcome<Self> {
        Held::new(address).map(Self)
    }

    pub(super) fn memory(&self) -> Outcome<(User<u8>, usize)> {
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 8])?;
        self.0.call(GET_POINTER, &[at])?;
        let memory = Width::of_process().read(at)?;
        Ok((User::new(memory), self.0.tell(GET_SIZE, &[])? as usize))
    }

    pub(super) fn bytes(&self) -> Outcome<Vec<u8>> {
        let (memory, room) = self.memory()?;
        let len = self.0.tell(GET_LEN, &[])? as usize;
        Ok(memory.read_all(len.min(room))?)
    }

    pub(super) fn time(&self) -> (Option<i64>, Option<i64>) {
        const HAS_NO_END: HResult = HResult(0x0004_0273);
        let read = || -> Outcome<_> {
            let scratch = Scratch::new()?;
            let at = scratch.put(&[0; 16])?;
            let result = self.0.call(GET_TIME, &[at, at + 8])?;
            let [start, end]: [i64; 2] = User::new(at).read()?;
            Ok((Some(start), (result != HAS_NO_END).then_some(end)))
        };
        read().unwrap_or((None, None))
    }

    pub(super) fn finish(&self, len: usize, mark: Mark) -> Outcome<()> {
        let scratch = Scratch::new()?;
        let times = [mark.start.to_le_bytes(), mark.end.to_le_bytes()].concat();
        let at = scratch.put(&times)?;
        self.0.call(SET_LEN, &[len as u64])?;
        self.0.call(SET_TIME, &[at, at + 8])?;
        self.0.call(SET_SYNC_POINT, &[mark.is_sync_point.into()])?;
        self.0.call(SET_GAP, &[mark.is_gap.into()])?;
        self.0.call(SET_PREROLL, &[mark.is_preroll.into()])?;
        Ok(())
    }
}
