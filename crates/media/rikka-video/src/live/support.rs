use rikka_gpu::{VideoChroma, VideoDepth, VideoDeviceHandles, VideoFormat};
use rikka_vulkan::vk;

use rikka_video_core::init;

use crate::live::decoder::LiveCodec;
use crate::live::gpu_decoder::vulkan_decoder;

pub(crate) fn decodes(handles: &VideoDeviceHandles, codec: LiveCodec, format: VideoFormat) -> bool {
    if format.chroma == VideoChroma::Yuv444 && !handles.features.full_chroma {
        return false;
    }
    if init::ensure().is_err() || vulkan_decoder(codec).is_none() {
        return false;
    }
    let operations = handles
        .queue_families
        .iter()
        .fold(vk::VideoCodecOperationFlagsKHR::NONE, |all, family| {
            all | family.video_ops
        });
    match codec {
        LiveCodec::H264 if format == VideoFormat::default() => {
            let operation = vk::VideoCodecOperationFlagsKHR::DECODE_H264;
            let mut profile = vk::VideoDecodeH264ProfileInfoKHR::default()
                .std_profile_idc(vk::H264ProfileIdc::HIGH);
            let mut limits = vk::VideoDecodeH264CapabilitiesKHR::default();
            operations.contains(operation)
                && capable(handles, operation, format, &mut profile, &mut limits)
        }
        LiveCodec::Hevc => {
            let operation = vk::VideoCodecOperationFlagsKHR::DECODE_H265;
            let mut profile =
                vk::VideoDecodeH265ProfileInfoKHR::default().std_profile_idc(format.h265_profile());
            let mut limits = vk::VideoDecodeH265CapabilitiesKHR::default();
            operations.contains(operation)
                && capable(handles, operation, format, &mut profile, &mut limits)
        }
        LiveCodec::Vp9 if format.chroma == VideoChroma::Yuv420 => {
            let operation = vk::VideoCodecOperationFlagsKHR::DECODE_VP9;
            let mut profile =
                vk::VideoDecodeVP9ProfileInfoKHR::default().std_profile(match format.depth {
                    VideoDepth::Eight => vk::VP9Profile::TYPE_0,
                    VideoDepth::Ten => vk::VP9Profile::TYPE_2,
                });
            let mut limits = vk::VideoDecodeVP9CapabilitiesKHR::default();
            operations.contains(operation)
                && capable(handles, operation, format, &mut profile, &mut limits)
        }
        LiveCodec::Av1 if format.chroma == VideoChroma::Yuv420 => {
            let operation = vk::VideoCodecOperationFlagsKHR::DECODE_AV1;
            let mut profile =
                vk::VideoDecodeAV1ProfileInfoKHR::default().std_profile(vk::AV1Profile::MAIN);
            let mut limits = vk::VideoDecodeAV1CapabilitiesKHR::default();
            operations.contains(operation)
                && capable(handles, operation, format, &mut profile, &mut limits)
        }
        LiveCodec::H264 | LiveCodec::Vp8 | LiveCodec::Vp9 | LiveCodec::Av1 => false,
    }
}

fn capable<P, L>(
    handles: &VideoDeviceHandles,
    operation: vk::VideoCodecOperationFlagsKHR,
    format: VideoFormat,
    codec_profile: &mut P,
    codec_limits: &mut L,
) -> bool
where
    P: for<'a> vk::Extends<vk::VideoProfileInfoKHR<'a>>,
    L: for<'a> vk::Extends<vk::VideoCapabilitiesKHR<'a>>,
{
    let profile = vk::VideoProfileInfoKHR::default()
        .video_codec_operation(operation)
        .chroma_subsampling(format.subsampling())
        .luma_bit_depth(format.component_depth())
        .chroma_bit_depth(format.component_depth())
        .push_next(codec_profile);
    let mut decoding = vk::VideoDecodeCapabilitiesKHR::default();
    let mut capabilities = vk::VideoCapabilitiesKHR::default()
        .push_next(codec_limits)
        .push_next(&mut decoding);
    unsafe {
        handles.instance.get_physical_device_video_capabilities(
            handles.physical_device,
            &profile,
            &mut capabilities,
        )
    }
    .is_ok()
}
