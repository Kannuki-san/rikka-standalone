use std::sync::Arc;

use ash::vk;
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_video::Profile;
use rikka_sync::Mutex;

use super::descriptor::resource_of;
use super::device::Owner;
use super::heap::{Bytes, Resource, Texture};
use super::list::{ListSlot, record};
use crate::driver::result;
use crate::driver::slot::Slot;
use crate::gpu::{Device, Error};
use crate::kmt::structures;
use crate::video::{Decoded, Feed, Given, Names, Task, ways};

structures! {
    Configuration {
        profile: [u8; 16],
        encryption: [u8; 16],
        interlacing: u32,
    }
    CreateDecoder {
        mask: u32,
        configuration: Configuration,
        session: u64,
    }
    CreateHeap {
        mask: u32,
        configuration: Configuration,
        size: [u32; 2],
        format: u32,
        rate: [u32; 2],
        bit_rate: u32,
        most_kept: u32,
        session: u64,
    }
    Argument {
        kind: u32,
        padding: u32,
        data: u64,
        len: u32,
        end: u32,
    }
    Input {
        arguments: [Argument; MOST_ARGUMENTS],
        argument_count: u32,
        padding: u32,
        references: u64,
        reference_parts: u64,
        reference_heaps: u64,
        reference_count: u32,
        more_padding: u32,
        coded: u64,
        coded_offset: u64,
        coded_len: u64,
        decryption: [u64; 5],
        heap: u64,
    }
    Output {
        texture: u64,
        part: u32,
        padding: u32,
        converts: u32,
        more_padding: u32,
        reference: u64,
        reference_part: u32,
        spaces: [u32; 2],
        size: [u32; 2],
        end: u32,
    }
}

const MOST_ARGUMENTS: usize = 10;

const _: () = assert!(size_of::<CreateDecoder>() == 48);
const _: () = assert!(size_of::<CreateHeap>() == 80);
const _: () = assert!(size_of::<Input>() == 352);
const _: () = assert!(size_of::<Output>() == 56);

mod parameter {
    pub(super) const PICTURE: u32 = 0;
    pub(super) const MATRICES: u32 = 1;
    pub(super) const SLICES: u32 = 2;
}

#[derive(Debug)]
pub(super) struct DecoderState {
    device: &'static Device,
    profile: Profile,
    feed: Mutex<Option<(Task, Arc<Feed>)>>,
}

#[derive(Debug)]
pub(super) struct Room(Task);

impl DecoderState {
    fn feed(&self, task: Task) -> Result<Arc<Feed>, Error> {
        let mut feed = self.feed.lock();
        if let Some((known, feed)) = &*feed
            && *known == task
        {
            return Ok(feed.clone());
        }
        let made = Arc::new(Feed::new(self.device, task, ways(self.profile)[0])?);
        *feed = Some((task, made.clone()));
        Ok(made)
    }
}

pub(super) fn create(owner: Owner, request: User<CreateDecoder>, slot: Slot<DecoderState>) -> u32 {
    let made = || -> Result<(), Error> {
        let device = owner.get().ok_or(Error::NoGpu)?.gpu;
        let asked = request.read()?;
        let profile = Profile::from_identifier(&asked.configuration.profile);
        Ok(slot.put(Some(Box::new(DecoderState {
            device,
            profile: profile.ok_or(NtStatus::NOT_SUPPORTED)?,
            feed: Mutex::new(None),
        })))?)
    };
    result::made(made())
}

pub(super) fn destroy(_owner: Owner, slot: Slot<DecoderState>) {
    slot.take();
}

pub(super) fn create_heap(_owner: Owner, request: User<CreateHeap>, slot: Slot<Room>) -> u32 {
    let made = || {
        let asked = request.read()?;
        let profile = Profile::from_identifier(&asked.configuration.profile);
        slot.put(Some(Box::new(Room(Task {
            profile: profile.ok_or(NtStatus::NOT_SUPPORTED)?,
            format: asked.format,
            size: asked.size,
        }))))
    };
    result::of(made())
}

pub(super) fn destroy_heap(_owner: Owner, slot: Slot<Room>) {
    slot.take();
}

#[derive(Debug)]
pub(super) struct Order {
    feed: Arc<Feed>,
    parameters: Option<Vec<u8>>,
    matrices: Option<Vec<u8>>,
    slices: Option<Vec<u8>>,
    coded: Bytes,
    names: Names,
    texture: &'static Texture,
    part: u32,
}

fn name(resource: &Resource, part: u32) -> u64 {
    u64::from(resource.number) << 32 | u64::from(part)
}

impl Order {
    fn new(
        decoder: &DecoderState,
        output: User<Output>,
        input: User<Input>,
    ) -> Result<Self, Error> {
        use rikka_nt_kernel::subsystem::Argument as _;
        const MOST_REFERENCES: u32 = 128;
        const MISSING: NtStatus = NtStatus::INVALID_PARAMETER;
        let (output, input) = (output.read()?, input.read()?);
        let count = (input.argument_count as usize).min(MOST_ARGUMENTS);
        let argument = |kind: u32| {
            { input.arguments[..count].iter() }
                .find(|argument| argument.kind == kind)
                .map(|argument| User::<u8>::new(argument.data).read_all(argument.len as usize))
                .transpose()
        };
        let resource = resource_of(output.texture).ok_or(MISSING)?;
        let own = match resource_of(output.reference).filter(|_| output.converts != 0) {
            Some(reference) => name(reference, output.reference_part),
            None => name(resource, output.part),
        };
        let count = input.reference_count.min(MOST_REFERENCES) as usize;
        let resources = User::<u64>::new(input.references).read_all(count)?;
        let parts = match User::<u32>::new(input.reference_parts).given() {
            Some(parts) => parts.read_all(count)?,
            None => vec![0; count],
        };
        let others = resources.into_iter().zip(parts).map(|(resource, part)| {
            resource_of(resource).map_or(u64::MAX, |resource| name(resource, part))
        });
        let room = Slot::<Room>::from_raw(input.heap).get().ok_or(MISSING)?;
        let coded = { resource_of(input.coded).and_then(Resource::bytes) }.ok_or(MISSING)?;
        let left = coded.len.saturating_sub(input.coded_offset);
        Ok(Self {
            feed: decoder.feed(room.0)?,
            parameters: argument(parameter::PICTURE)?,
            matrices: argument(parameter::MATRICES)?,
            slices: argument(parameter::SLICES)?,
            coded: Bytes {
                offset: coded.offset + input.coded_offset,
                len: input.coded_len.min(left),
                address: coded.address + input.coded_offset,
                mapped: coded.mapped.map(|mapped| mapped + input.coded_offset),
                ..*coded
            },
            names: Names {
                own,
                others: others.collect(),
            },
            texture: resource.texture().ok_or(MISSING)?,
            part: output.part,
        })
    }

    pub(super) fn coded_len(&self) -> u64 {
        self.coded.len
    }

    pub(super) fn coded(&self) -> Option<&[u8]> {
        let start = self.coded.mapped? as *const u8;
        Some(unsafe { std::slice::from_raw_parts(start, self.coded.len as usize) })
    }

    pub(super) fn read_back(&self, raw: &ash::Device, commands: vk::CommandBuffer, to: vk::Buffer) {
        let copies = [vk::BufferCopy::default()
            .src_offset(self.coded.offset)
            .size(self.coded.len)];
        unsafe { raw.cmd_copy_buffer(commands, self.coded.buffer, to, &copies) };
    }

    pub(super) fn decode(&self, coded: &[u8]) -> Option<Decoded> {
        self.feed.begin();
        self.feed.take(Given {
            parameters: self.parameters.as_deref(),
            matrices: self.matrices.as_deref(),
            slices: self.slices.as_deref(),
            bitstream: Some(coded),
        });
        self.feed.finish(Some(self.names.clone()))
    }

    pub(super) fn hand_on(
        &self,
        raw: &ash::Device,
        commands: vk::CommandBuffer,
        decoded: &Decoded,
    ) {
        let (_, level, layer) = self.texture.part(self.part);
        let extent = self.texture.level_extent(level);
        let room = [extent.width, extent.height];
        decoded.copy_to(raw, commands, self.texture.image, (level, layer), room);
    }
}

pub(super) fn decode(
    list: ListSlot,
    decoder: Slot<DecoderState>,
    output: User<Output>,
    input: User<Input>,
) {
    let Some(decoder) = decoder.get() else {
        return;
    };
    match Order::new(decoder, output, input) {
        Ok(order) => {
            let order = Arc::new(order);
            record(list, move |recording| {
                recording.orders.push(order.clone());
                Ok(())
            });
        }
        Err(error) => tracing::error!("failed to read picture to decode: {error}"),
    }
}
