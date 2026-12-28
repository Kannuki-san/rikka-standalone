use rikka_nt_abi::NtStatus;
use rikka_sync::Mutex;

use super::device::{Owner, answer, unreadable};
use super::handle::{Handle, find, keep};
use super::result;
use super::surface::Surface;
use super::video::{Description, buffer, identifier_at, profile_of};
use crate::driver::fields::{Fields, write_pointer};
use crate::gpu::Error;
use crate::video::{Feed, Given};

#[derive(Debug)]
pub(super) struct DecoderState {
    feed: Feed,
    target: Mutex<Option<(&'static Surface, u32)>>,
}

pub(super) fn create(owner: Owner, request: u64) -> u32 {
    const RAW_AT: u64 = 48;
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    let done = || -> Result<(), Error> {
        let read = || -> Result<_, NtStatus> {
            let mut asked = Fields::new(request);
            let profile = profile_of(identifier_at(asked.pointer()?)?);
            let description = Description::read(&mut asked)?;
            let raw = Fields::new(asked.pointer()? + RAW_AT).word()?;
            Ok((profile, description, raw, asked.skip_pointer()))
        };
        let (profile, description, raw, handle_at) = read().map_err(unreadable)?;
        let task = description.task(profile.ok_or(Error::NoGpu)?);
        let decoder = Box::new(DecoderState {
            feed: Feed::new(state.device, task, raw)?,
            target: Mutex::new(None),
        });
        write_pointer(handle_at, keep(decoder)).map_err(unreadable)
    };
    answer(done())
}

pub(super) fn destroy(owner: Owner, decoder: Handle<DecoderState>) -> u32 {
    if let Some(state) = owner.get() {
        state.recorder.hand_over();
    }
    drop(decoder.take());
    result::OK
}

pub(super) fn set_target(_owner: Owner, request: u64) -> u32 {
    let read = || -> Result<_, NtStatus> {
        let mut asked = Fields::new(request);
        let decoder = find::<DecoderState>(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        let surface = find::<Surface>(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        *decoder.target.lock() = Some((surface, asked.word()?));
        Ok(())
    };
    result::of(read())
}

fn named(request: u64) -> Option<&'static DecoderState> {
    find(Fields::new(request).pointer().ok()?)
}

pub(super) fn begin(_owner: Owner, request: u64) -> u32 {
    match named(request) {
        Some(decoder) => {
            decoder.feed.begin();
            result::OK
        }
        None => result::INVALID_ARGUMENT,
    }
}

struct Buffer {
    memory: &'static Surface,
    kind: u32,
    offset: u32,
    len: u32,
}

impl Buffer {
    fn read(list: &mut Fields) -> Result<Self, NtStatus> {
        const REST: usize = 6;
        let memory = find(list.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        let [kind, _, offset, len] = list.words()?;
        list.words::<REST>()?;
        list.pointer()?;
        list.finish();
        Ok(Self {
            memory,
            kind,
            offset,
            len,
        })
    }

    fn bytes(&self) -> Option<&'static [u8]> {
        let end = u64::from(self.offset) + u64::from(self.len);
        let start = match self.memory.program_memory() {
            Some(start) => start,
            None => {
                let resource = self.memory.resource?;
                let start = resource.storage()?.latest().mapped()?;
                (end <= resource.len).then_some(start)?
            }
        };
        let start = (start + u64::from(self.offset)) as *const u8;
        let is_inside = end <= u64::from(self.memory.extent.width);
        is_inside.then(|| unsafe { std::slice::from_raw_parts(start, self.len as usize) })
    }
}

pub(super) fn take(_owner: Owner, request: u64) -> u32 {
    const MOST_BUFFERS: u32 = 16;
    let read = || -> Result<_, NtStatus> {
        let mut asked = Fields::new(request);
        let decoder = find::<DecoderState>(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        let count = asked.word()?.min(MOST_BUFFERS);
        let mut list = Fields::new(asked.pointer()?);
        let buffers = (0..count)
            .map(|_| Buffer::read(&mut list))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((decoder, buffers))
    };
    let Ok((decoder, buffers)) = read() else {
        return result::INVALID_ARGUMENT;
    };
    let bytes = |kind: u32| {
        let mut buffers = buffers.iter();
        buffers.find(|buffer| buffer.kind == kind)?.bytes()
    };
    decoder.feed.take(Given {
        parameters: bytes(buffer::PARAMETERS),
        matrices: bytes(buffer::MATRICES),
        slices: bytes(buffer::SLICES),
        bitstream: bytes(buffer::BITSTREAM),
    });
    result::OK
}

pub(super) fn end(owner: Owner, request: u64) -> u32 {
    let (Some(state), Some(decoder)) = (owner.get(), named(request)) else {
        return result::INVALID_ARGUMENT;
    };
    let Some((surface, part)) = *decoder.target.lock() else {
        return result::INVALID_ARGUMENT;
    };
    let (Some(resource), Some(texture)) = (surface.resource, surface.texture()) else {
        return result::INVALID_ARGUMENT;
    };
    if let Some(decoded) = decoder.feed.finish(None) {
        let place = texture.place(surface.subresource(part));
        surface.change();
        state.post(move |pipeline| pipeline.context.take_decoded(resource, place, &decoded));
        state.recorder.hand_over();
    }
    result::OK
}

pub(super) fn extension(_owner: Owner, request: u64) -> u32 {
    const REPORTS: u32 = 7;
    let done = || -> Result<(), NtStatus> {
        let mut asked = Fields::new(request);
        asked.pointer()?;
        if asked.word()? != REPORTS {
            return Err(NtStatus::NOT_SUPPORTED);
        }
        asked.pointer()?;
        let output = asked.pointer()?;
        if output == 0 {
            return Ok(());
        }
        let mut output = Fields::new(output);
        let (data, len) = (output.pointer()?, output.word()?);
        rikka_nt_kernel::subsystem::copy_out(data, &vec![0; len as usize])
    };
    result::of(done())
}
