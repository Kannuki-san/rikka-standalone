use ash::vk;
use rikka_nt_kernel::subsystem::User;

use super::descriptor;
use super::heap::{Bytes, Contained, Resource, Texture};
use super::list::{ListSlot, Recording, layers_of, record};
use crate::gpu::{EVERYTHING, Error, FeedbackWay, Format, Rows, Slice};
use crate::kmt::structures;

structures! {
    MapSize {
        purpose: u32,
        region: [u32; 2],
        padding: u32,
        width: u64,
        height: u64,
        layers: u16,
        levels: u16,
        more_padding: u32,
        map: [u64; 2],
    }
}

const FINEST: u32 = 189;
const USED: u32 = 190;
const DXGI_R32_UINT: u32 = 42;
const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;

#[derive(Clone, Copy, Debug)]
pub(super) struct Feedback {
    is_of_finest: bool,
    region_bits: [u32; 2],
    level_count: u32,
}

impl Feedback {
    pub(super) fn new(format: u32, region: [u32; 2], level_count: u32) -> Option<Self> {
        matches!(format, FINEST | USED).then(|| Self {
            is_of_finest: format == FINEST,
            region_bits: region.map(|side| side.max(1).ilog2()),
            level_count,
        })
    }

    pub(super) fn format() -> Option<Format> {
        Format::color(DXGI_R32_UINT)
    }

    pub(super) fn map_extent(&self, extent: vk::Extent3D) -> vk::Extent3D {
        let [across, down] = self.region_bits;
        vk::Extent3D {
            width: extent.width.div_ceil(1 << across),
            height: extent.height.div_ceil(1 << down),
            depth: 1,
        }
    }

    pub(super) fn region_bits(&self) -> [u32; 2] {
        self.region_bits
    }
}

pub(super) fn tell_size(at: u64) -> Result<(), rikka_nt_abi::NtStatus> {
    let at = User::<MapSize>::new(at);
    let mut asked = at.read()?;
    let [across, down] = asked.region.map(|side| u64::from(side.max(1)));
    asked.map = [asked.width.div_ceil(across), asked.height.div_ceil(down)];
    at.write(asked)
}

pub(super) fn is_way(mode: u32) -> bool {
    matches!(mode, mode::ENCODE | mode::DECODE)
}

mod mode {
    pub(super) const ENCODE: u32 = 4;
    pub(super) const DECODE: u32 = 5;
}

#[derive(Clone, Copy)]
enum Plain {
    Picture(&'static Texture),
    Memory(Bytes),
}

struct Transfer {
    map: &'static Texture,
    feedback: Feedback,
    plain: Plain,
    plain_part: u32,
    layer: u32,
    level: u32,
    decodes: bool,
}

const WORD_LEN: u32 = 4;

impl Transfer {
    fn copy_map(&self, extent: vk::Extent3D, bits: &Slice) -> [vk::BufferImageCopy; 1] {
        [vk::BufferImageCopy::default()
            .buffer_offset(bits.offset)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_array_layer(self.layer)
                    .layer_count(1),
            )
            .image_extent(extent)]
    }

    fn run(&self, recording: &mut Recording) -> Result<(), Error> {
        let device = recording.device;
        let (raw, commands) = (&device.raw, recording.commands);
        let level = if self.feedback.is_of_finest {
            0
        } else {
            self.level
        };
        let whole = self.map.extent;
        let extent = vk::Extent3D {
            width: (whole.width >> level).max(1),
            height: (whole.height >> level).max(1),
            depth: 1,
        };
        let extent = match self.plain {
            Plain::Picture(picture) => {
                let of_part = picture.level_extent(picture.part(self.plain_part).1);
                vk::Extent3D {
                    width: whole.width.min(of_part.width),
                    height: whole.height.min(of_part.height),
                    depth: 1,
                }
            }
            Plain::Memory(_) => extent,
        };
        let row_len = match self.plain {
            Plain::Picture(_) => extent.width.next_multiple_of(WORD_LEN),
            Plain::Memory(_) => extent.width.next_multiple_of(256),
        };
        let bits_len = u64::from(whole.width) * u64::from(whole.height) * u64::from(WORD_LEN);
        let bytes_len = u64::from(row_len) * u64::from(extent.height);
        let bits = recording.pool.own_scratch(device, bits_len)?;
        let bytes = recording.pool.own_scratch(device, bytes_len)?;
        let map_copy = self.copy_map(whole, &bits);
        recording.barrier(EVERYTHING);
        unsafe {
            raw.cmd_copy_image_to_buffer(commands, self.map.image, GENERAL, bits.buffer, &map_copy);
        }
        if !self.decodes {
            self.copy_plain(recording, &bytes, (extent, row_len, bytes_len));
        }
        recording.barrier(EVERYTHING);
        let way = match (self.decodes, self.feedback.is_of_finest) {
            (true, true) => FeedbackWay::Finest,
            (true, false) => FeedbackWay::Level(level),
            (false, true) => FeedbackWay::FromFinest,
            (false, false) => FeedbackWay::FromLevel(level),
        };
        device.turn_feedback(
            commands,
            [
                Rows {
                    address: bits.address,
                    row_len: whole.width,
                },
                Rows {
                    address: bytes.address,
                    row_len: row_len / WORD_LEN,
                },
            ],
            [extent.width, extent.height],
            way,
        );
        recording.restore_compute();
        recording.barrier(EVERYTHING);
        if self.decodes {
            self.copy_plain(recording, &bytes, (extent, row_len, bytes_len));
        } else {
            unsafe {
                raw.cmd_copy_buffer_to_image(
                    commands,
                    bits.buffer,
                    self.map.image,
                    GENERAL,
                    &map_copy,
                );
            }
        }
        recording.barrier(EVERYTHING);
        Ok(())
    }

    fn copy_plain(
        &self,
        recording: &Recording,
        bytes: &Slice,
        (extent, row_len, len): (vk::Extent3D, u32, u64),
    ) {
        let (raw, commands) = (&recording.device.raw, recording.commands);
        match self.plain {
            Plain::Picture(picture) => {
                let copies = [vk::BufferImageCopy::default()
                    .buffer_offset(bytes.offset)
                    .buffer_row_length(row_len)
                    .image_subresource(layers_of(picture, self.plain_part))
                    .image_extent(extent)];
                unsafe {
                    if self.decodes {
                        raw.cmd_copy_buffer_to_image(
                            commands,
                            bytes.buffer,
                            picture.image,
                            GENERAL,
                            &copies,
                        );
                    } else {
                        raw.cmd_copy_image_to_buffer(
                            commands,
                            picture.image,
                            GENERAL,
                            bytes.buffer,
                            &copies,
                        );
                    }
                }
            }
            Plain::Memory(memory) => {
                let copy = vk::BufferCopy::default().size(len.min(memory.len));
                unsafe {
                    if self.decodes {
                        let copies = [copy.src_offset(bytes.offset).dst_offset(memory.offset)];
                        raw.cmd_copy_buffer(commands, bytes.buffer, memory.buffer, &copies);
                    } else {
                        let copies = [copy.src_offset(memory.offset).dst_offset(bytes.offset)];
                        raw.cmd_copy_buffer(commands, memory.buffer, bytes.buffer, &copies);
                    }
                }
            }
        }
    }
}

pub(super) fn resolve(
    slot: ListSlot,
    (to, to_part): (&'static Resource, u32),
    (from, from_part): (&'static Resource, u32),
    mode: u32,
) {
    const ALL: u32 = u32::MAX;
    let decodes = mode == mode::DECODE;
    let (map, map_part, plain, plain_part) = if decodes {
        (from, from_part, to, to_part)
    } else {
        (to, to_part, from, from_part)
    };
    let Some(map) = map.texture() else {
        return;
    };
    let Some(feedback) = map.feedback else {
        return;
    };
    let plain = match &plain.contained {
        Contained::Texture(picture) => Plain::Picture(picture),
        Contained::Bytes(bytes) => Plain::Memory(*bytes),
    };
    let level_count = if feedback.is_of_finest {
        1
    } else {
        feedback.level_count
    };
    let part_count = level_count * map.layer_count;
    let parts: Vec<(u32, u32)> = if map_part == ALL || plain_part == ALL {
        (0..part_count).map(|part| (part, part)).collect()
    } else {
        vec![(map_part, plain_part)]
    };
    record(slot, move |recording| {
        recording.stop_drawing();
        for (part, plain_part) in &parts {
            let transfer = Transfer {
                map,
                feedback,
                plain,
                plain_part: *plain_part,
                layer: part / level_count % map.layer_count,
                level: part % level_count,
                decodes,
            };
            transfer.run(recording)?;
        }
        Ok(())
    });
}

pub(super) fn create_view(owner: super::device::Owner, _of: u64, map: u64, handle: u64) {
    let resource = descriptor::resource_of(map);
    if let (Some(state), Some(resource)) = (owner.get(), resource) {
        match super::view::feedback(state.gpu, resource) {
            Ok(made) => descriptor::write(state.gpu, handle, &made),
            Err(error) => tracing::error!("failed to make view: {error}"),
        }
    }
}
