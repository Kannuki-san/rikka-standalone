use std::ffi::{CStr, c_void};

use ash::vk::native as standard;
use ash::{khr, vk};
use rikka_nt_video::Profile;

pub(crate) const VP9_DECODING: &CStr = c"VK_KHR_video_decode_vp9";
const DECODES_VP9: vk::VideoCodecOperationFlagsKHR = vk::VideoCodecOperationFlagsKHR::from_raw(8);

#[repr(C)]
struct Vp9Structure {
    kind: vk::StructureType,
    next: *const c_void,
    number: u32,
}

const VP9_CAPABILITIES: i32 = 1_000_514_001;
const VP9_PROFILE: i32 = 1_000_514_003;

#[repr(C)]
pub(super) struct Vp9Picture {
    kind: vk::StructureType,
    next: *const c_void,
    pub(super) information: *const rikka_nt_video::vp9::PictureInfo,
    pub(super) names: [i32; 3],
    pub(super) header_offset: u32,
    pub(super) compressed_offset: u32,
    pub(super) tiles_offset: u32,
}

impl Vp9Picture {
    pub(super) fn new(
        information: &rikka_nt_video::vp9::PictureInfo,
        names: [i32; 3],
        [header_offset, compressed_offset, tiles_offset]: [u32; 3],
    ) -> Self {
        const KIND: i32 = 1_000_514_002;
        Self {
            kind: vk::StructureType::from_raw(KIND),
            next: std::ptr::null(),
            information,
            names,
            header_offset,
            compressed_offset,
            tiles_offset,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Codec {
    profile: Profile,
    is_deep: bool,
}

impl Codec {
    pub(super) fn new(profile: Profile, is_deep: bool) -> Self {
        Self {
            profile,
            is_deep: is_deep || profile.is_deep(),
        }
    }

    pub(super) fn index(self) -> usize {
        match (self.profile, self.is_deep) {
            (Profile::H264, _) => 0,
            (Profile::HevcMain, _) => 1,
            (Profile::HevcMain10, _) => 2,
            (Profile::Vp9, _) => 3,
            (Profile::Vp9Deep, _) => 4,
            (Profile::Av1, false) => 5,
            (Profile::Av1, true) => 6,
        }
    }

    pub(super) fn extension(self) -> &'static CStr {
        match self.profile {
            Profile::H264 => khr::video_decode_h264::NAME,
            Profile::HevcMain | Profile::HevcMain10 => khr::video_decode_h265::NAME,
            Profile::Vp9 | Profile::Vp9Deep => VP9_DECODING,
            Profile::Av1 => khr::video_decode_av1::NAME,
        }
    }

    pub(super) fn format(self) -> vk::Format {
        if self.is_deep {
            vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16
        } else {
            vk::Format::G8_B8R8_2PLANE_420_UNORM
        }
    }

    pub(super) fn with_profile<R>(self, work: impl FnOnce(&vk::VideoProfileInfoKHR<'_>) -> R) -> R {
        use vk::VideoCodecOperationFlagsKHR as Operation;
        let depth = if self.is_deep {
            vk::VideoComponentBitDepthFlagsKHR::TYPE_10
        } else {
            vk::VideoComponentBitDepthFlagsKHR::TYPE_8
        };
        let mut h264 = vk::VideoDecodeH264ProfileInfoKHR::default()
            .std_profile_idc(standard::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH)
            .picture_layout(vk::VideoDecodeH264PictureLayoutFlagsKHR::INTERLACED_INTERLEAVED_LINES);
        let mut hevc =
            vk::VideoDecodeH265ProfileInfoKHR::default().std_profile_idc(if self.is_deep {
                standard::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN_10
            } else {
                standard::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN
            });
        let mut av1 = vk::VideoDecodeAV1ProfileInfoKHR::default()
            .std_profile(standard::StdVideoAV1Profile_STD_VIDEO_AV1_PROFILE_MAIN)
            .film_grain_support(true);
        let vp9 = Vp9Structure {
            kind: vk::StructureType::from_raw(VP9_PROFILE),
            next: std::ptr::null(),
            number: if self.is_deep { 2 } else { 0 },
        };
        let (operation, next): (_, *const c_void) = match self.profile {
            Profile::H264 => (Operation::DECODE_H264, (&raw mut h264).cast()),
            Profile::HevcMain | Profile::HevcMain10 => {
                (Operation::DECODE_H265, (&raw mut hevc).cast())
            }
            Profile::Vp9 | Profile::Vp9Deep => (DECODES_VP9, (&raw const vp9).cast()),
            Profile::Av1 => (Operation::DECODE_AV1, (&raw mut av1).cast()),
        };
        let mut information = vk::VideoProfileInfoKHR::default()
            .video_codec_operation(operation)
            .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
            .luma_bit_depth(depth)
            .chroma_bit_depth(depth);
        information.p_next = next;
        work(&information)
    }

    pub(super) fn with_capabilities<R>(self, work: impl FnOnce(*mut c_void) -> R) -> R {
        let mut h264 = vk::VideoDecodeH264CapabilitiesKHR::default();
        let mut hevc = vk::VideoDecodeH265CapabilitiesKHR::default();
        let mut av1 = vk::VideoDecodeAV1CapabilitiesKHR::default();
        let mut vp9 = Vp9Structure {
            kind: vk::StructureType::from_raw(VP9_CAPABILITIES),
            next: std::ptr::null(),
            number: 0,
        };
        work(match self.profile {
            Profile::H264 => (&raw mut h264).cast(),
            Profile::HevcMain | Profile::HevcMain10 => (&raw mut hevc).cast(),
            Profile::Vp9 | Profile::Vp9Deep => (&raw mut vp9).cast(),
            Profile::Av1 => (&raw mut av1).cast(),
        })
    }
}
