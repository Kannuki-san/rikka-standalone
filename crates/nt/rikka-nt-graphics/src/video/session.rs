use std::ffi::c_void;

use rikka_nt_video::{Bitstream, Info, Parameters, Picture};
use rikka_vulkan::vk;

use super::codec::Codec;
use super::decoder::Kept;
use super::engine::{Engine, Limits};
use crate::gpu::{Device, Error};

#[derive(Debug)]
pub(super) struct Session {
    pub(super) raw: vk::VideoSessionKHR,
    memory: Vec<vk::DeviceMemory>,
}

pub(super) fn is_second_field(picture: &Picture) -> bool {
    matches!(&picture.parameters, Parameters::H264(parameters) if parameters.is_second_field)
}

impl Session {
    pub(super) fn new(
        device: &Device,
        engine: &Engine,
        codec: Codec,
        limits: &Limits,
        extent: vk::Extent2D,
        slots: u32,
    ) -> Result<Self, Error> {
        let raw = codec.with_profile(|profile| {
            let information = vk::VideoSessionCreateInfoKHR::default()
                .queue_family_index(engine.family)
                .video_profile(profile)
                .picture_format(codec.format())
                .max_coded_extent(extent)
                .reference_picture_format(codec.format())
                .max_dpb_slots(slots)
                .max_active_reference_pictures(limits.references.min(slots - 1))
                .std_header_version(&limits.header);
            unsafe { device.raw.create_video_session(&information) }
        })?;
        let mut session = Self {
            raw,
            memory: Vec::new(),
        };
        session
            .fill(device)
            .inspect_err(|_| session.destroy(device))?;
        Ok(session)
    }

    fn fill(&mut self, device: &Device) -> Result<(), Error> {
        let wanted = unsafe { device.raw.get_video_session_memory_requirements(self.raw)? };
        let mut binds = Vec::new();
        for one in &wanted {
            let needed = one.memory_requirements;
            let kind = device
                .gpu
                .memory
                .find_type(
                    needed.memory_type_bits,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )
                .or_else(|| {
                    let any = vk::MemoryPropertyFlags::empty();
                    device.gpu.memory.find_type(needed.memory_type_bits, any)
                })
                .ok_or(Error::Call(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY))?;
            let information = vk::MemoryAllocateInfo::default()
                .allocation_size(needed.size)
                .memory_type_index(kind);
            let memory = unsafe { device.raw.allocate_memory(&information)? };
            self.memory.push(memory);
            binds.push(
                vk::BindVideoSessionMemoryInfoKHR::default()
                    .memory_bind_index(one.memory_bind_index)
                    .memory(memory)
                    .memory_size(needed.size),
            );
        }
        unsafe { device.raw.bind_video_session_memory(self.raw, &binds)? };
        Ok(())
    }

    pub(super) fn destroy(&self, device: &Device) {
        unsafe {
            device.raw.destroy_video_session(self.raw);
            for memory in &self.memory {
                device.raw.free_memory(*memory);
            }
        }
    }

    pub(super) fn parameters(
        &self,
        device: &Device,
        picture: &Picture,
    ) -> Result<vk::VideoSessionParametersKHR, Error> {
        let create = |next: *const c_void| -> Result<_, Error> {
            let information = vk::VideoSessionParametersCreateInfoKHR {
                p_next: next,
                ..vk::VideoSessionParametersCreateInfoKHR::default().video_session(self.raw)
            };
            Ok(unsafe { device.raw.create_video_session_parameters(&information)? })
        };
        match &picture.parameters {
            Parameters::H264(given) => {
                let sequences = [given.sequence];
                let mut own = given.picture;
                own.p_scaling_lists = &raw const given.matrices;
                let pictures = [own];
                let add = vk::VideoDecodeH264SessionParametersAddInfoKHR::default()
                    .std_spss(&sequences)
                    .std_ppss(&pictures);
                let information = vk::VideoDecodeH264SessionParametersCreateInfoKHR::default()
                    .max_std_sps_count(1)
                    .max_std_pps_count(1)
                    .parameters_add_info(&add);
                create((&raw const information).cast())
            }
            Parameters::Hevc(given) => {
                let mut video = given.video;
                video.p_profile_tier_level = &raw const given.level;
                video.p_dec_pic_buf_mgr = &raw const given.kept;
                let mut sequence = given.sequence;
                sequence.p_profile_tier_level = &raw const given.level;
                sequence.p_dec_pic_buf_mgr = &raw const given.kept;
                sequence.p_short_term_ref_pic_set = given.sets.as_ptr();
                let mut own = given.picture;
                if let Some(matrices) = &given.matrices {
                    own.p_scaling_lists = matrices;
                }
                let (videos, sequences, pictures) = ([video], [sequence], [own]);
                let add = vk::VideoDecodeH265SessionParametersAddInfoKHR::default()
                    .std_vpss(&videos)
                    .std_spss(&sequences)
                    .std_ppss(&pictures);
                let information = vk::VideoDecodeH265SessionParametersCreateInfoKHR::default()
                    .max_std_vps_count(1)
                    .max_std_sps_count(1)
                    .max_std_pps_count(1)
                    .parameters_add_info(&add);
                create((&raw const information).cast())
            }
            Parameters::Av1(given) => {
                let mut sequence = given.sequence;
                sequence.p_color_config = &raw const given.color;
                let information = vk::VideoDecodeAV1SessionParametersCreateInfoKHR::default()
                    .std_sequence_header(&sequence);
                create((&raw const information).cast())
            }
            Parameters::Vp9(_) => Ok(vk::VideoSessionParametersKHR::null()),
        }
    }
}

const NO_SLOT: u8 = 0xff;

pub(super) fn with_picture<R>(
    picture: &Picture,
    known: &[(usize, Kept)],
    bitstream: &Bitstream,
    slot_of: &dyn Fn(u8) -> Option<i32>,
    work: impl FnOnce(&[*const c_void], *const c_void, *const c_void) -> R,
) -> Result<R, Error> {
    const MISMATCH: Error = Error::Call(vk::Result::ERROR_VALIDATION_FAILED);
    let all = || {
        known
            .iter()
            .map(|(_, kept)| kept.info)
            .chain([picture.info])
    };
    let offsets: Vec<u32> = bitstream.pieces.iter().map(|(start, _)| *start).collect();
    let slot_named = |surface: Option<u8>| surface.and_then(slot_of);
    let finish = |infos: Vec<*const c_void>, next: *const c_void| {
        let (own, others) = infos.split_last().ok_or(MISMATCH)?;
        Ok(work(others, *own, next))
    };
    match &picture.parameters {
        Parameters::H264(given) => {
            let infos: Vec<_> = all()
                .filter_map(|info| match info {
                    Info::H264(info) => Some(info),
                    _ => None,
                })
                .collect();
            let infos: Vec<_> = infos
                .iter()
                .map(|info| vk::VideoDecodeH264DpbSlotInfoKHR::default().std_reference_info(info))
                .collect();
            let next = vk::VideoDecodeH264PictureInfoKHR::default()
                .std_picture_info(&given.info)
                .slice_offsets(&offsets);
            let infos = infos.iter().map(|info| std::ptr::from_ref(info).cast());
            finish(infos.collect(), (&raw const next).cast())
        }
        Parameters::Hevc(given) => {
            let infos: Vec<_> = all()
                .filter_map(|info| match info {
                    Info::Hevc(info) => Some(info),
                    _ => None,
                })
                .collect();
            let infos: Vec<_> = infos
                .iter()
                .map(|info| vk::VideoDecodeH265DpbSlotInfoKHR::default().std_reference_info(info))
                .collect();
            let slots = |surfaces: [Option<u8>; 8]| {
                let mut slots = [NO_SLOT; 8];
                let found = surfaces.into_iter().filter_map(slot_named);
                for (to, slot) in slots.iter_mut().zip(found) {
                    *to = slot as u8;
                }
                slots
            };
            let mut information = given.info;
            information.ref_pic_set_st_curr_before = slots(given.before);
            information.ref_pic_set_st_curr_after = slots(given.after);
            information.ref_pic_set_lt_curr = slots(given.long);
            let next = vk::VideoDecodeH265PictureInfoKHR::default()
                .std_picture_info(&information)
                .slice_segment_offsets(&offsets);
            let infos = infos.iter().map(|info| std::ptr::from_ref(info).cast());
            finish(infos.collect(), (&raw const next).cast())
        }
        Parameters::Vp9(given) => {
            let mut information = given.info;
            information.p_color_config = &raw const given.color;
            information.p_loop_filter = &raw const given.loop_filter;
            information.p_segmentation = &raw const given.segmentation;
            let names = given.names.map(|surface| slot_named(surface).unwrap_or(-1));
            let start = offsets.first().copied().unwrap_or(0);
            let [compressed, tiles] = given.offsets.map(|offset| start + offset);
            let next = vk::VideoDecodeVP9PictureInfoKHR::default()
                .std_picture_info(&information)
                .reference_name_slot_indices(names)
                .uncompressed_header_offset(start)
                .compressed_header_offset(compressed)
                .tiles_offset(tiles);
            let infos = all().map(|_| std::ptr::null()).collect();
            finish(infos, (&raw const next).cast())
        }
        Parameters::Av1(given) => {
            let infos: Vec<_> = all()
                .filter_map(|info| match info {
                    Info::Av1(info) => Some(info),
                    _ => None,
                })
                .collect();
            let infos: Vec<_> = infos
                .iter()
                .map(|info| vk::VideoDecodeAV1DpbSlotInfoKHR::default().std_reference_info(info))
                .collect();
            let lens: Vec<u32> = bitstream.pieces.iter().map(|(_, len)| *len).collect();
            let mut tiles = given.tile_info;
            tiles.p_mi_col_starts = given.tiles.column_starts.as_ptr();
            tiles.p_mi_row_starts = given.tiles.row_starts.as_ptr();
            tiles.p_width_in_sbs_minus1 = given.tiles.widths.as_ptr();
            tiles.p_height_in_sbs_minus1 = given.tiles.heights.as_ptr();
            let mut information = given.info;
            information.p_tile_info = &raw const tiles;
            information.p_quantization = &raw const given.quantization;
            information.p_segmentation = &raw const given.segmentation;
            information.p_loop_filter = &raw const given.loop_filter;
            information.p_cdef = &raw const given.directions;
            information.p_loop_restoration = &raw const given.restoration;
            information.p_global_motion = &raw const given.motion;
            if let Some(grain) = &given.grain {
                information.p_film_grain = grain;
            }
            let names = given.names.map(|surface| slot_named(surface).unwrap_or(-1));
            let next = vk::VideoDecodeAV1PictureInfoKHR::default()
                .std_picture_info(&information)
                .reference_name_slot_indices(names)
                .tile_offsets(&offsets)
                .tile_sizes(&lens);
            let infos = infos.iter().map(|info| std::ptr::from_ref(info).cast());
            finish(infos.collect(), (&raw const next).cast())
        }
    }
}
