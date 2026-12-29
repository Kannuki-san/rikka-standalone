use rikka_gpu::VideoFormat;
use rikka_vulkan::vk;

use crate::Codec;
use crate::device::VideoDevice;
use crate::error::{Error, Result};
use crate::profile::Profile;

#[derive(Clone, Copy, Debug)]
pub(crate) struct H264Limits {
    pub(crate) max_level: rikka_vulkan::vk::H264LevelIdc,
    pub(crate) min_qp: i32,
    pub(crate) max_qp: i32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct H265Limits {
    pub(crate) max_level: rikka_vulkan::vk::H265LevelIdc,
    pub(crate) min_qp: i32,
    pub(crate) max_qp: i32,
    pub(crate) ctb_sizes: vk::VideoEncodeH265CtbSizeFlagsKHR,
    pub(crate) transform_sizes: vk::VideoEncodeH265TransformBlockSizeFlagsKHR,
    pub(crate) syntax: vk::VideoEncodeH265StdFlagsKHR,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CodecLimits {
    H264(H264Limits),
    H265(H265Limits),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Capabilities {
    pub(crate) size_alignment: u64,
    pub(crate) granularity: vk::Extent2D,
    pub(crate) min_extent: vk::Extent2D,
    pub(crate) max_extent: vk::Extent2D,
    pub(crate) dpb_slots: u32,
    pub(crate) header_version: vk::ExtensionProperties,
    pub(crate) separate_references: bool,
    pub(crate) rate_modes: vk::VideoEncodeRateControlModeFlagsKHR,
    pub(crate) quality_levels: u32,
    pub(crate) codec: CodecLimits,
    pub(crate) picture_format: vk::Format,
    pub(crate) reference_format: vk::Format,
}

impl Capabilities {
    pub(crate) fn query(
        device: &VideoDevice,
        profile: &Profile,
        codec: Codec,
        format: VideoFormat,
    ) -> Result<Capabilities> {
        if !device.encode_ops.contains(codec.operation()) {
            return Err(Error::Unsupported(codec.to_string()));
        }
        let mut h264 = vk::VideoEncodeH264CapabilitiesKHR::default();
        let mut h265 = vk::VideoEncodeH265CapabilitiesKHR::default();
        let mut encode = vk::VideoEncodeCapabilitiesKHR::default();
        let video = vk::VideoCapabilitiesKHR::default();
        let video = match codec {
            Codec::H264 => video.push_next(&mut h264),
            Codec::H265 => video.push_next(&mut h265),
        };
        let mut video = video.push_next(&mut encode);
        unsafe {
            device.instance.get_physical_device_video_capabilities(
                device.physical,
                profile.info(),
                &mut video,
            )
        }
        .map_err(|error| match error {
            vk::Result::ERROR_VIDEO_PROFILE_CODEC_NOT_SUPPORTED_KHR
            | vk::Result::ERROR_VIDEO_PROFILE_OPERATION_NOT_SUPPORTED_KHR
            | vk::Result::ERROR_VIDEO_PROFILE_FORMAT_NOT_SUPPORTED_KHR
            | vk::Result::ERROR_VIDEO_PICTURE_LAYOUT_NOT_SUPPORTED_KHR => {
                Error::Unsupported(codec.to_string())
            }
            other => Error::Vulkan(other),
        })?;
        let vk::VideoCapabilitiesKHR {
            flags,
            min_bitstream_buffer_size_alignment,
            picture_access_granularity,
            min_coded_extent,
            max_coded_extent,
            max_dpb_slots,
            max_active_reference_pictures,
            std_header_version,
            ..
        } = video;
        let (codec_limits, predicted) = match codec {
            Codec::H264 => (
                CodecLimits::H264(H264Limits {
                    max_level: h264.max_level_idc,
                    min_qp: h264.min_qp,
                    max_qp: h264.max_qp,
                }),
                h264.max_p_picture_l0_reference_count,
            ),
            Codec::H265 => (
                CodecLimits::H265(H265Limits {
                    max_level: h265.max_level_idc,
                    min_qp: h265.min_qp,
                    max_qp: h265.max_qp,
                    ctb_sizes: h265.ctb_sizes,
                    transform_sizes: h265.transform_block_sizes,
                    syntax: h265.std_syntax_flags,
                }),
                h265.max_p_picture_l0_reference_count,
            ),
        };
        if predicted == 0 || max_active_reference_pictures == 0 || max_dpb_slots < 2 {
            return Err(Error::Unsupported(format!("{codec} predicted pictures")));
        }
        let image = |usage| offered(device, profile, format.image(), usage);
        let picture_format = image(vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR)?;
        let reference_format = image(vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR)?;
        Ok(Capabilities {
            size_alignment: min_bitstream_buffer_size_alignment.max(1),
            granularity: picture_access_granularity,
            min_extent: min_coded_extent,
            max_extent: max_coded_extent,
            dpb_slots: max_dpb_slots,
            header_version: std_header_version,
            separate_references: flags
                .contains(vk::VideoCapabilityFlagsKHR::SEPARATE_REFERENCE_IMAGES),
            rate_modes: encode.rate_control_modes,
            quality_levels: encode.max_quality_levels.max(1),
            codec: codec_limits,
            picture_format,
            reference_format,
        })
    }

    pub(crate) fn qp_range(&self) -> (i32, i32) {
        match self.codec {
            CodecLimits::H264(limits) => (limits.min_qp, limits.max_qp),
            CodecLimits::H265(limits) => (limits.min_qp, limits.max_qp),
        }
    }
}

fn offered(
    device: &VideoDevice,
    profile: &Profile,
    wanted: vk::Format,
    usage: vk::ImageUsageFlags,
) -> Result<vk::Format> {
    let mut list = *profile.list();
    let info = vk::PhysicalDeviceVideoFormatInfoKHR::default()
        .image_usage(usage)
        .push_next(&mut list);
    let formats = unsafe {
        device
            .instance
            .get_physical_device_video_format_properties(device.physical, &info)
    }?;
    match formats.iter().any(|offered| offered.format == wanted) {
        true => Ok(wanted),
        false => Err(Error::Unsupported(format!(
            "{wanted:?} pictures for {usage:?}"
        ))),
    }
}
