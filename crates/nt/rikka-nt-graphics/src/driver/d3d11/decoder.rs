use rikka_nt_kernel::subsystem::{User, copy_out};
use rikka_nt_video::Profile;
use rikka_sync::Mutex;

use super::calls::{Owner, make, resource_of};
use super::processor::made;
use super::result;
use crate::driver::fields::{Address, Record, Request, requests};
use crate::driver::immediate::resource::Resource;
use crate::driver::slot::Slot;
use crate::gpu::Error;
use crate::video::{DESCRIPTION_LEN, Feed, Given, SLICES_LEN, Task, profiles, ways};

requests! {
    CreateDecoder {
        description: DecoderDescription,
        encryptions: [u32; 12],
        raw: u32,
    }
    DecoderDescription {
        profile: [u32; 4],
        width: u32,
        height: u32,
        format: u32,
    }
    CreateOutput {
        resource: Address,
        profile: [u32; 4],
        level: u32,
        layer: u32,
        layer_count: u32,
    }
    BeginFrame {
        output: Address,
        key: Address,
        key_len: u32,
    }
    GivenBuffer {
        resource: Address,
        kind: u32,
        index: u32,
        offset: u32,
        len: u32,
        first_block: u32,
        block_count: u32,
        width: u32,
        height: u32,
        stride: u32,
        reserved: u32,
        vector: Address,
        vector_len: u32,
        is_partly_encrypted: u32,
        encrypted: [u32; 3],
    }
    GivenBuffer1 {
        resource: Address,
        kind: u32,
        offset: u32,
        len: u32,
        vector: Address,
        vector_len: u32,
        mapping: Address,
        mapping_count: u32,
    }
    Extension {
        function: u32,
        input: Address,
        input_len: u32,
        output: Address,
        output_len: u32,
    }
}

mod buffer {
    pub(super) const PARAMETERS: u32 = 1;
    pub(super) const MATRICES: u32 = 5;
    pub(super) const SLICES: u32 = 6;
    pub(super) const BITSTREAM: u32 = 7;
}

fn identifier(words: [u32; 4]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (to, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
        *to = word.to_le_bytes();
    }
    bytes
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Target {
    pub(super) resource: &'static Resource,
    pub(super) level: u32,
    pub(super) layer: u32,
}

#[derive(Debug)]
pub(super) struct DecoderState {
    feed: Feed,
    target: Mutex<Option<Target>>,
}

type DecoderSlot = Slot<DecoderState>;

pub(super) fn profile_count(owner: Owner, to: User<u32>) {
    if let Some(state) = owner.get() {
        let _ = to.write(profiles(state.device).len() as u32);
    }
}

pub(super) fn profile(owner: Owner, index: u32, to: u64) {
    let found = owner.get().and_then(|state| {
        let profiles = profiles(state.device);
        profiles.get(index as usize).copied()
    });
    if let Some(profile) = found {
        let _ = copy_out(to, &profile.identifier());
    }
}

pub(super) fn check_format(owner: Owner, profile: User<[u8; 16]>, format: u32, to: User<u32>) {
    let is_made = || {
        let task = Task {
            profile: Profile::from_identifier(&profile.read().ok()?)?,
            format,
            size: [0; 2],
        };
        task.limits(owner.get()?.device)
    };
    let _ = to.write(is_made().is_some().into());
}

fn task_of(asked: DecoderDescription) -> Option<Task> {
    Some(Task {
        profile: Profile::from_identifier(&identifier(asked.profile))?,
        format: asked.format,
        size: [asked.width, asked.height],
    })
}

fn described(owner: Owner, request: Request<DecoderDescription>) -> Option<Profile> {
    let task = task_of(request.read().ok()?)?;
    task.limits(owner.get()?.device)?;
    Some(task.profile)
}

pub(super) fn configuration_count(
    owner: Owner,
    request: Request<DecoderDescription>,
    to: User<u32>,
) {
    let count = described(owner, request).map_or(0, |profile| ways(profile).len());
    let _ = to.write(count as u32);
}

pub(super) fn configuration(
    owner: Owner,
    request: Request<DecoderDescription>,
    index: u32,
    to: User<u32>,
) {
    let profile = described(owner, request);
    let raw = profile.and_then(|profile| ways(profile).get(index as usize));
    if let Some(raw) = raw {
        let _ = to.write_all(&crate::video::configuration(*raw));
    }
}

fn buffers(asked: DecoderDescription) -> [(u32, u32); 4] {
    let coded_len = task_of(asked).map_or(0, |task| task.coded_len());
    [
        (buffer::PARAMETERS, DESCRIPTION_LEN),
        (buffer::MATRICES, DESCRIPTION_LEN),
        (buffer::SLICES, SLICES_LEN),
        (buffer::BITSTREAM, coded_len),
    ]
}

pub(super) fn buffer_count(_owner: Owner, request: Request<DecoderDescription>, to: User<u32>) {
    let count = request.read().map_or(0, |asked| buffers(asked).len());
    let _ = to.write(count as u32);
}

pub(super) fn buffer_information(
    _owner: Owner,
    request: Request<DecoderDescription>,
    index: u32,
    to: User<u32>,
) {
    const IS_READ_BACK: u32 = 3;
    let found = request
        .read()
        .ok()
        .and_then(|asked| buffers(asked).get(index as usize).copied());
    if let Some((kind, len)) = found {
        let _ = to.write_all(&[kind, len, IS_READ_BACK]);
    }
}

pub(super) fn create(
    owner: Owner,
    request: Request<CreateDecoder>,
    slot: DecoderSlot,
    _runtime: u64,
) -> u32 {
    make(owner, slot, |device| {
        let CreateDecoder {
            description, raw, ..
        } = request.read()?;
        let task = task_of(description).ok_or(Error::NoGpu)?;
        Ok(DecoderState {
            feed: Feed::new(device, task, raw)?,
            target: Mutex::new(None),
        })
    });
    made(slot)
}

pub(super) fn destroy(owner: Owner, slot: DecoderSlot) {
    if let Some(state) = owner.get() {
        state.recorder.hand_over();
    }
    drop(slot.take());
}

pub(super) fn create_output(
    owner: Owner,
    request: Request<CreateOutput>,
    slot: Slot<Target>,
    _runtime: u64,
) -> u32 {
    make(owner, slot, |_| {
        let asked = request.read()?;
        Ok(Target {
            resource: resource_of(asked.resource.0)?,
            level: asked.level,
            layer: asked.layer,
        })
    });
    made(slot)
}

pub(super) fn destroy_output(_owner: Owner, slot: Slot<Target>) {
    drop(slot.take());
}

pub(super) fn begin(_owner: Owner, slot: DecoderSlot, request: Request<BeginFrame>) -> u32 {
    use rikka_nt_kernel::subsystem::Argument as _;
    let target = request
        .read()
        .ok()
        .and_then(|asked| Slot::<Target>::from_raw(asked.output.0).get());
    let (Some(state), Some(target)) = (slot.get(), target) else {
        return result::INVALID_ARGUMENT;
    };
    state.feed.begin();
    *state.target.lock() = Some(*target);
    result::OK
}

impl DecoderState {
    fn take(&self, given: &[(Address, u32, u32, u32)]) -> Option<()> {
        let bytes = |wanted: u32| {
            let (resource, _, offset, len) = given
                .iter()
                .copied()
                .find(|(_, kind, ..)| *kind == wanted)?;
            let resource = resource_of(resource.0).ok()?;
            let end = u64::from(offset) + u64::from(len);
            let start = resource.storage()?.latest().mapped()? + u64::from(offset);
            (end <= resource.len)
                .then(|| unsafe { std::slice::from_raw_parts(start as *const u8, len as usize) })
        };
        self.feed.take(Given {
            parameters: bytes(buffer::PARAMETERS),
            matrices: bytes(buffer::MATRICES),
            slices: bytes(buffer::SLICES),
            bitstream: bytes(buffer::BITSTREAM),
        });
        Some(())
    }
}

pub(super) fn submit(
    _owner: Owner,
    slot: DecoderSlot,
    count: u32,
    buffers: Request<GivenBuffer>,
) -> u32 {
    let given = buffers.read_all(count as usize).map(|given| {
        let parts = |one: &GivenBuffer| (one.resource, one.kind, one.offset, one.len);
        given.iter().map(parts).collect::<Vec<_>>()
    });
    take(slot, given.ok())
}

pub(super) fn submit_1(
    _owner: Owner,
    slot: DecoderSlot,
    count: u32,
    buffers: Request<GivenBuffer1>,
) -> u32 {
    let given = buffers.read_all(count as usize).map(|given| {
        let parts = |one: &GivenBuffer1| (one.resource, one.kind, one.offset, one.len);
        given.iter().map(parts).collect::<Vec<_>>()
    });
    take(slot, given.ok())
}

fn take(slot: DecoderSlot, given: Option<Vec<(Address, u32, u32, u32)>>) -> u32 {
    let taken = slot
        .get()
        .zip(given)
        .and_then(|(state, given)| state.take(&given));
    if taken.is_some() {
        result::OK
    } else {
        result::INVALID_ARGUMENT
    }
}

pub(super) fn end(owner: Owner, slot: DecoderSlot) {
    let (Some(device), Some(state)) = (owner.get(), slot.get()) else {
        return;
    };
    let Some(target) = state.target.lock().take() else {
        return;
    };
    if let Some(decoded) = state.feed.finish(None) {
        device.settle();
        device.recorder.post(move |context| {
            context.take_decoded(target.resource, (target.level, target.layer), &decoded)
        });
        device.recorder.hand_over();
    }
}

pub(super) fn extension(_owner: Owner, _slot: DecoderSlot, request: Request<Extension>) -> u32 {
    const REPORTS: u32 = 7;
    match request.read() {
        Ok(asked) if asked.function == REPORTS => {
            let nothing = vec![0_u8; asked.output_len as usize];
            result::of(copy_out(asked.output.0, &nothing))
        }
        Ok(asked) => {
            tracing::debug!(asked.function, "extension of video decoder");
            result::INVALID_ARGUMENT
        }
        Err(_) => result::INVALID_ARGUMENT,
    }
}

pub(super) fn query(owner: Owner, kind: u32, _len: u32, data: u64) {
    const NV12: u32 = 103;
    const P010: u32 = 104;
    const DECODER: u32 = 4;
    const UNSUPPORTED: u32 = 0x8;
    requests! {
        DecoderCapabilities {
            profile: [u32; 4],
            width: u32,
            height: u32,
            rate: [u32; 2],
            bit_rate: u32,
            encryption: Address,
        }
    }
    if kind != DECODER {
        return;
    }
    let Ok(asked) = Request::<DecoderCapabilities>::new(data).read() else {
        return;
    };
    let is_known = Profile::from_identifier(&identifier(asked.profile))
        .zip(owner.get())
        .and_then(|(profile, state)| {
            let task = Task {
                profile,
                format: if profile.is_deep() { P010 } else { NV12 },
                size: [asked.width, asked.height],
            };
            task.limits(state.device)
        })
        .is_some();
    let answer = Record::default().zeros(36).pointer(0);
    let at = data + answer.bytes().len() as u64;
    let _ = User::new(at).write(if is_known { 0 } else { UNSUPPORTED });
}
