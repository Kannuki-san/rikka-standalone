use crate::bytes::array;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;
use rustix::thread::futex;

use crate::cpu::{blocked, copy_in, copy_out};
use crate::io::{Progress, Request};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Function {
    Connect = 1,
    Disconnect = 2,
    CreateObject = 3,
    CloseObject = 4,
    Write = 5,
    Read = 6,
    Call = 7,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Piece {
    pub(super) at: u64,
    pub(super) len: usize,
}

#[derive(Debug, Default)]
pub(super) struct Reply {
    is_there: AtomicU32,
    answer: Mutex<Answer>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Answer {
    pub(super) status: NtStatus,
    pub(super) information: u64,
    pub(super) bytes: Vec<u8>,
}

impl Reply {
    fn give(&self, status: NtStatus, information: u64) {
        let mut answer = self.answer.lock();
        answer.status = status;
        answer.information = information;
        drop(answer);
        self.is_there.store(1, Ordering::Release);
        let _ = futex::wake(&self.is_there, futex::Flags::empty(), u32::MAX >> 1);
    }

    pub(super) fn wait(&self) -> Result<Answer, NtStatus> {
        while self.is_there.load(Ordering::Acquire) == 0 {
            let _ = blocked(|| futex::wait(&self.is_there, futex::Flags::empty(), 0, None));
        }
        let answer = self.answer.lock().clone();
        if answer.status.is_success() {
            Ok(answer)
        } else {
            Err(answer.status)
        }
    }
}

#[derive(Debug)]
pub(super) enum Asker {
    Request(Arc<Request>),
    Opening(Arc<Reply>),
    Nobody,
}

#[derive(Debug)]
pub(super) struct Message {
    pub(super) function: Function,
    pub(super) process: u64,
    pub(super) object: u64,
    pub(super) input: Vec<u8>,
    pub(super) output: Vec<Piece>,
    pub(super) output_len: usize,
    pub(super) asker: Asker,
}

const DESCRIPTOR_LEN: usize = 0x28;

impl Message {
    fn shown(&self, id: u64, capacity: usize) -> Vec<u8> {
        let shown = self.input.len().min(capacity - DESCRIPTOR_LEN);
        let mut bytes = Vec::with_capacity(DESCRIPTOR_LEN + shown);
        for word in [id, self.process, self.object] {
            bytes.extend(word.to_le_bytes());
        }
        for half in [
            self.function as u32,
            self.input.len() as u32,
            self.output_len as u32,
            0,
        ] {
            bytes.extend(half.to_le_bytes());
        }
        bytes.extend(&self.input[..shown]);
        bytes
    }

    fn is_wanted(&self) -> bool {
        match &self.asker {
            Asker::Request(request) => request.is_pending(),
            Asker::Opening(_) | Asker::Nobody => true,
        }
    }

    fn answer(&self, offset: usize, bytes: &[u8]) -> Result<(), NtStatus> {
        match &self.asker {
            Asker::Request(request) => {
                let mut skipped = offset;
                let mut rest = bytes;
                for piece in &self.output {
                    if skipped >= piece.len {
                        skipped -= piece.len;
                        continue;
                    }
                    let (now, later) = rest.split_at(rest.len().min(piece.len - skipped));
                    let at = piece.at + skipped as u64;
                    request.process().write_memory(at, now)?;
                    rest = later;
                    skipped = 0;
                }
                Ok(())
            }
            Asker::Opening(reply) => {
                let mut answer = reply.answer.lock();
                let end = (offset + bytes.len()).min(self.output_len);
                let len = answer.bytes.len().max(end);
                answer.bytes.resize(len, 0);
                if offset < end {
                    answer.bytes[offset..end].copy_from_slice(&bytes[..end - offset]);
                }
                Ok(())
            }
            Asker::Nobody => Ok(()),
        }
    }

    fn end(self, status: NtStatus, information: u64) {
        match self.asker {
            Asker::Request(request) => {
                if request.claim() {
                    request.complete_moved(status, &[], information as usize);
                }
            }
            Asker::Opening(reply) => reply.give(status, information),
            Asker::Nobody => {}
        }
    }
}

#[derive(Debug, Default)]
struct State {
    is_closed: bool,
    waiting: VecDeque<(u64, Message)>,
    underway: HashMap<u64, Message>,
    readers: VecDeque<Arc<Request>>,
}

#[derive(Debug, Default)]
pub(super) struct Queue {
    state: Mutex<State>,
    last_id: AtomicU64,
}

struct Transfer {
    id: u64,
    at: u64,
    len: usize,
    offset: usize,
}

fn word(bytes: &[u8], at: usize) -> Result<u64, NtStatus> {
    array(bytes, at)
        .map(u64::from_le_bytes)
        .ok_or(NtStatus::INVALID_BUFFER_SIZE)
}

impl Transfer {
    fn read(bytes: &[u8], buffer_at: usize) -> Result<Self, NtStatus> {
        let sizes = word(bytes, buffer_at + 8)?;
        Ok(Self {
            id: word(bytes, 0)?,
            at: word(bytes, buffer_at)?,
            len: (sizes & 0xffff_ffff) as usize,
            offset: (sizes >> 32) as usize,
        })
    }
}

impl Queue {
    pub(super) fn send(&self, message: Message) -> Result<(), NtStatus> {
        let id = self.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut state = self.state.lock();
        if state.is_closed {
            return Err(NtStatus::PIPE_DISCONNECTED);
        }
        if let Asker::Request(request) = &message.asker {
            request.defer();
        }
        while let Some(reader) = state.readers.pop_front() {
            if reader.claim() {
                let shown = message.shown(id, reader.capacity());
                state.underway.insert(id, message);
                drop(state);
                reader.complete(NtStatus::SUCCESS, &shown);
                return Ok(());
            }
        }
        state.waiting.push_back((id, message));
        Ok(())
    }

    pub(super) fn next(&self, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        const BUFFER_TOO_SMALL: NtStatus = NtStatus(0xc000_0023);
        if request.capacity() < DESCRIPTOR_LEN {
            return Err(BUFFER_TOO_SMALL);
        }
        let mut state = self.state.lock();
        if state.is_closed {
            return Err(NtStatus::PIPE_DISCONNECTED);
        }
        while let Some((id, message)) = state.waiting.pop_front() {
            if message.is_wanted() {
                let shown = message.shown(id, request.capacity());
                state.underway.insert(id, message);
                return Ok(Progress::done(shown));
            }
        }
        request.defer();
        state.readers.push_back(request.clone());
        Ok(Progress::Pending)
    }

    pub(super) fn complete(&self, bytes: &[u8]) -> Result<(), NtStatus> {
        const LEN: usize = 0x28;
        const STATUS_AT: usize = 8;
        const INFORMATION_AT: usize = 0x10;
        const BUFFER_AT: usize = 0x18;
        if bytes.len() != LEN {
            return Err(NtStatus::INVALID_BUFFER_SIZE);
        }
        let transfer = Transfer::read(bytes, BUFFER_AT)?;
        let mut status = NtStatus(word(bytes, STATUS_AT)? as u32);
        let mut information = word(bytes, INFORMATION_AT)?;
        let mut answer = vec![0; transfer.len];
        copy_in(transfer.at, &mut answer)?;
        let found = self.state.lock().underway.remove(&transfer.id);
        let message = found
            .filter(Message::is_wanted)
            .ok_or(NtStatus::CANCELLED)?;
        if !answer.is_empty()
            && let Err(failed) = message.answer(transfer.offset, &answer)
        {
            (status, information) = (failed, 0);
        }
        message.end(status, information);
        Ok(())
    }

    pub(super) fn read_input(&self, bytes: &[u8]) -> Result<(), NtStatus> {
        let transfer = Transfer::read(bytes, 8)?;
        let part = {
            let state = self.state.lock();
            let message = state.underway.get(&transfer.id);
            let input = &message.ok_or(NtStatus::CANCELLED)?.input;
            let start = transfer.offset.min(input.len());
            let end = (start + transfer.len).min(input.len());
            input[start..end].to_vec()
        };
        copy_out(transfer.at, &part)
    }

    pub(super) fn write_output(&self, bytes: &[u8]) -> Result<(), NtStatus> {
        let transfer = Transfer::read(bytes, 8)?;
        let mut answer = vec![0; transfer.len];
        copy_in(transfer.at, &mut answer)?;
        let state = self.state.lock();
        let message = state.underway.get(&transfer.id);
        message
            .ok_or(NtStatus::CANCELLED)?
            .answer(transfer.offset, &answer)
    }

    pub(super) fn close(&self) {
        let (messages, readers) = {
            let mut state = self.state.lock();
            state.is_closed = true;
            let mut messages: Vec<_> = state
                .waiting
                .drain(..)
                .map(|(_, message)| message)
                .collect();
            messages.extend(state.underway.drain().map(|(_, message)| message));
            (messages, std::mem::take(&mut state.readers))
        };
        for message in messages {
            message.end(NtStatus::PIPE_DISCONNECTED, 0);
        }
        for reader in readers {
            if reader.claim() {
                reader.complete(NtStatus::PIPE_DISCONNECTED, &[]);
            }
        }
    }
}
