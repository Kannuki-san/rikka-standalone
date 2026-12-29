use std::ffi::c_void;

use rikka_nt_video::Profile;
use rikka_vulkan::vk;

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

    pub(super) fn extension(self) -> vk::Extension {
        match self.profile {
            Profile::H264 => vk::Extension::KhrVideoDecodeH264,
            Profile::HevcMain | Profile::HevcMain10 => vk::Extension::KhrVideoDecodeH265,
            Profile::Vp9 | Profile::Vp9Deep => vk::Extension::KhrVideoDecodeVp9,
            Profile::Av1 => vk::Extension::KhrVideoDecodeAv1,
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
            .std_profile_idc(vk::H264ProfileIdc::HIGH)
            .picture_layout(vk::VideoDecodeH264PictureLayoutFlagsKHR::INTERLACED_INTERLEAVED_LINES);
        let mut hevc =
            vk::VideoDecodeH265ProfileInfoKHR::default().std_profile_idc(if self.is_deep {
                vk::H265ProfileIdc::MAIN_10
            } else {
                vk::H265ProfileIdc::MAIN
            });
        let mut av1 = vk::VideoDecodeAV1ProfileInfoKHR::default()
            .std_profile(vk::AV1Profile::MAIN)
            .film_grain_support(true);
        let mut vp9 = vk::VideoDecodeVP9ProfileInfoKHR::default().std_profile(if self.is_deep {
            vk::VP9Profile::TYPE_2
        } else {
            vk::VP9Profile::TYPE_0
        });
        let information = vk::VideoProfileInfoKHR::default()
            .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
            .luma_bit_depth(depth)
            .chroma_bit_depth(depth);
        let information = match self.profile {
            Profile::H264 => information
                .video_codec_operation(Operation::DECODE_H264)
                .push_next(&mut h264),
            Profile::HevcMain | Profile::HevcMain10 => information
                .video_codec_operation(Operation::DECODE_H265)
                .push_next(&mut hevc),
            Profile::Vp9 | Profile::Vp9Deep => information
                .video_codec_operation(Operation::DECODE_VP9)
                .push_next(&mut vp9),
            Profile::Av1 => information
                .video_codec_operation(Operation::DECODE_AV1)
                .push_next(&mut av1),
        };
        work(&information)
    }

    pub(super) fn with_capabilities<R>(self, work: impl FnOnce(*mut c_void) -> R) -> R {
        let mut h264 = vk::VideoDecodeH264CapabilitiesKHR::default();
        let mut hevc = vk::VideoDecodeH265CapabilitiesKHR::default();
        let mut av1 = vk::VideoDecodeAV1CapabilitiesKHR::default();
        let mut vp9 = vk::VideoDecodeVP9CapabilitiesKHR::default();
        work(match self.profile {
            Profile::H264 => (&raw mut h264).cast(),
            Profile::HevcMain | Profile::HevcMain10 => (&raw mut hevc).cast(),
            Profile::Vp9 | Profile::Vp9Deep => (&raw mut vp9).cast(),
            Profile::Av1 => (&raw mut av1).cast(),
        })
    }
}
