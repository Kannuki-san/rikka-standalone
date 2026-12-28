use std::ffi::c_void;

use ash::vk;
use rikka_nt_video::{Bitstream, Info, Parameters, Picture};

use super::codec::{Codec, Vp9Picture};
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

impl Engine {
    pub(super) fn destroy_parameters(
        &self,
        device: &Device,
        parameters: &mut vk::VideoSessionParametersKHR,
    ) {
        let parameters = std::mem::take(parameters);
        unsafe {
            (self.queue.destroy_video_session_parameters_khr)(
                device.raw.handle(),
                parameters,
                std::ptr::null(),
            );
        }
    }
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
        let handle = device.raw.handle();
        let mut session = Self {
            raw: vk::VideoSessionKHR::null(),
            memory: Vec::new(),
        };
        codec.with_profile(|profile| {
            let information = vk::VideoSessionCreateInfoKHR::default()
                .queue_family_index(engine.family)
                .video_profile(profile)
                .picture_format(codec.format())
                .max_coded_extent(extent)
                .reference_picture_format(codec.format())
                .max_dpb_slots(slots)
                .max_active_reference_pictures(limits.references.min(slots - 1))
                .std_header_version(&limits.header);
            unsafe {
                (engine.queue.create_video_session_khr)(
                    handle,
                    &information,
                    std::ptr::null(),
                    &mut session.raw,
                )
            }
            .result()
        })?;
        session
            .fill(device, engine)
            .inspect_err(|_| session.destroy(device, engine))?;
        Ok(session)
    }

    fn fill(&mut self, device: &Device, engine: &Engine) -> Result<(), Error> {
        let handle = device.raw.handle();
        let query = engine.queue.get_video_session_memory_requirements_khr;
        let mut count = 0;
        unsafe { query(handle, self.raw, &mut count, std::ptr::null_mut()) }.result()?;
        let mut wanted = vec![vk::VideoSessionMemoryRequirementsKHR::default(); count as usize];
        unsafe { query(handle, self.raw, &mut count, wanted.as_mut_ptr()) }.result()?;
        let mut binds = Vec::new();
        for one in &wanted {
            let needed = one.memory_requirements;
            let kind = device
                .memory_kind(
                    needed.memory_type_bits,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )
                .or_else(|| {
                    let any = vk::MemoryPropertyFlags::empty();
                    device.memory_kind(needed.memory_type_bits, any)
                })
                .ok_or(Error::Call(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY))?;
            let information = vk::MemoryAllocateInfo::default()
                .allocation_size(needed.size)
                .memory_type_index(kind);
            let memory = unsafe { device.raw.allocate_memory(&information, None)? };
            self.memory.push(memory);
            binds.push(
                vk::BindVideoSessionMemoryInfoKHR::default()
                    .memory_bind_index(one.memory_bind_index)
                    .memory(memory)
                    .memory_size(needed.size),
            );
        }
        unsafe {
            (engine.queue.bind_video_session_memory_khr)(
                handle,
                self.raw,
                binds.len() as u32,
                binds.as_ptr(),
            )
        }
        .result()?;
        Ok(())
    }

    pub(super) fn destroy(&self, device: &Device, engine: &Engine) {
        unsafe {
            (engine.queue.destroy_video_session_khr)(
                device.raw.handle(),
                self.raw,
                std::ptr::null(),
            );
            for memory in &self.memory {
                device.raw.free_memory(*memory, None);
            }
        }
    }

    pub(super) fn parameters(
        &self,
        device: &Device,
        engine: &Engine,
        picture: &Picture,
    ) -> Result<vk::VideoSessionParametersKHR, Error> {
        let create = |next: *const c_void| -> Result<_, Error> {
            let information = vk::VideoSessionParametersCreateInfoKHR {
                p_next: next,
                ..vk::VideoSessionParametersCreateInfoKHR::default().video_session(self.raw)
            };
            let mut made = vk::VideoSessionParametersKHR::null();
            unsafe {
                (engine.queue.create_video_session_parameters_khr)(
                    device.raw.handle(),
                    &information,
                    std::ptr::null(),
                    &mut made,
                )
            }
            .result()?;
            Ok(made)
        };
        match &picture.parameters {
            Parameters::H264(given) => {
                let sequences = [given.sequence];
                let mut own = given.picture;
                own.pScalingLists = &raw const given.matrices;
                let pictures = [own];
                let add = vk::VideoDecodeH264SessionParametersAddInfoKHR::default()
                    .std_sp_ss(&sequences)
                    .std_pp_ss(&pictures);
                let information = vk::VideoDecodeH264SessionParametersCreateInfoKHR::default()
                    .max_std_sps_count(1)
                    .max_std_pps_count(1)
                    .parameters_add_info(&add);
                create((&raw const information).cast())
            }
            Parameters::Hevc(given) => {
                let mut video = given.video;
                video.pProfileTierLevel = &raw const given.level;
                video.pDecPicBufMgr = &raw const given.kept;
                let mut sequence = given.sequence;
                sequence.pProfileTierLevel = &raw const given.level;
                sequence.pDecPicBufMgr = &raw const given.kept;
                sequence.pShortTermRefPicSet = given.sets.as_ptr();
                let mut own = given.picture;
                if let Some(matrices) = &given.matrices {
                    own.pScalingLists = matrices;
                }
                let (videos, sequences, pictures) = ([video], [sequence], [own]);
                let add = vk::VideoDecodeH265SessionParametersAddInfoKHR::default()
                    .std_vp_ss(&videos)
                    .std_sp_ss(&sequences)
                    .std_pp_ss(&pictures);
                let information = vk::VideoDecodeH265SessionParametersCreateInfoKHR::default()
                    .max_std_vps_count(1)
                    .max_std_sps_count(1)
                    .max_std_pps_count(1)
                    .parameters_add_info(&add);
                create((&raw const information).cast())
            }
            Parameters::Av1(given) => {
                let mut sequence = given.sequence;
                sequence.pColorConfig = &raw const given.color;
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
    const MISMATCH: Error = Error::Call(vk::Result::ERROR_VALIDATION_FAILED_EXT);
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
            information.RefPicSetStCurrBefore = slots(given.before);
            information.RefPicSetStCurrAfter = slots(given.after);
            information.RefPicSetLtCurr = slots(given.long);
            let next = vk::VideoDecodeH265PictureInfoKHR::default()
                .std_picture_info(&information)
                .slice_segment_offsets(&offsets);
            let infos = infos.iter().map(|info| std::ptr::from_ref(info).cast());
            finish(infos.collect(), (&raw const next).cast())
        }
        Parameters::Vp9(given) => {
            let mut information = given.info;
            information.color = &raw const given.color;
            information.loop_filter = &raw const given.loop_filter;
            information.segmentation = &raw const given.segmentation;
            let names = given.names.map(|surface| slot_named(surface).unwrap_or(-1));
            let start = offsets.first().copied().unwrap_or(0);
            let [compressed, tiles] = given.offsets.map(|offset| start + offset);
            let next = Vp9Picture::new(&information, names, [start, compressed, tiles]);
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
            tiles.pMiColStarts = given.tiles.column_starts.as_ptr();
            tiles.pMiRowStarts = given.tiles.row_starts.as_ptr();
            tiles.pWidthInSbsMinus1 = given.tiles.widths.as_ptr();
            tiles.pHeightInSbsMinus1 = given.tiles.heights.as_ptr();
            let mut information = given.info;
            information.pTileInfo = &raw const tiles;
            information.pQuantization = &raw const given.quantization;
            information.pSegmentation = &raw const given.segmentation;
            information.pLoopFilter = &raw const given.loop_filter;
            information.pCDEF = &raw const given.directions;
            information.pLoopRestoration = &raw const given.restoration;
            information.pGlobalMotion = &raw const given.motion;
            if let Some(grain) = &given.grain {
                information.pFilmGrain = grain;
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
