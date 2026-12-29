use rikka_vulkan::{Instance, vk};
use vk::Extension;

const DECODE_CODECS: [Extension; 4] = [
    Extension::KhrVideoDecodeH264,
    Extension::KhrVideoDecodeH265,
    Extension::KhrVideoDecodeAv1,
    Extension::KhrVideoDecodeVp9,
];
const ENCODE_CODECS: [Extension; 3] = [
    Extension::KhrVideoEncodeH264,
    Extension::KhrVideoEncodeH265,
    Extension::KhrVideoEncodeAv1,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoNeed {
    pub decode: bool,
    pub encode: bool,
}

impl VideoNeed {
    pub(crate) fn any(self) -> bool {
        self.decode || self.encode
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct VideoQueueFamilyInfo {
    pub index: u32,
    pub flags: vk::QueueFlags,
    pub video_ops: vk::VideoCodecOperationFlagsKHR,
}

#[derive(Clone, Debug)]
pub(crate) struct VideoSupport {
    pub extensions: vk::ExtensionSet,
    pub families: Vec<VideoQueueFamilyInfo>,
}

impl VideoSupport {
    /// Whether images may hold 4:4:4 video in two planes.
    pub(crate) fn has_full_chroma(&self) -> bool {
        self.extensions
            .contains(Extension::ExtYcbcr2plane444Formats)
    }

    pub(crate) fn has_maintenance1(&self) -> bool {
        self.extensions.contains(Extension::KhrVideoMaintenance1)
    }
}

pub(crate) fn detect(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    graphics_family: u32,
    offered: &vk::ExtensionSet,
    need: VideoNeed,
) -> Option<VideoSupport> {
    let has = |extension| offered.contains(extension);
    let codecs_in = |codecs: &[Extension]| -> vk::ExtensionSet {
        codecs.iter().copied().filter(|codec| has(*codec)).collect()
    };
    let decoders = codecs_in(&DECODE_CODECS);
    let encoders = codecs_in(&ENCODE_CODECS);
    let decode = need.decode && has(Extension::KhrVideoDecodeQueue) && !decoders.is_empty();
    let encode = need.encode && has(Extension::KhrVideoEncodeQueue) && !encoders.is_empty();
    if !has(Extension::KhrVideoQueue) || (!decode && !encode) {
        return None;
    }

    let family_count =
        unsafe { instance.get_physical_device_queue_family_properties2_len(physical) };
    let mut video_properties = vec![vk::QueueFamilyVideoPropertiesKHR::default(); family_count];
    let mut family_properties: Vec<vk::QueueFamilyProperties2<'_>> = video_properties
        .iter_mut()
        .map(|video| vk::QueueFamilyProperties2::default().push_next(video))
        .collect();
    unsafe {
        instance
            .get_physical_device_queue_family_properties2_into(physical, &mut family_properties);
    }

    let family_flags: Vec<vk::QueueFlags> = family_properties
        .iter()
        .map(|properties| properties.queue_family_properties.queue_flags)
        .collect();
    drop(family_properties);

    let family_doing = |needed: bool, op: vk::QueueFlags| {
        needed
            .then(|| {
                family_flags
                    .iter()
                    .zip(0u32..)
                    .find(|&(flags, index)| index != graphics_family && flags.contains(op))
            })
            .flatten()
            .map(|(&flags, index)| VideoQueueFamilyInfo {
                index,
                flags,
                video_ops: video_properties[index as usize].video_codec_operations,
            })
    };
    let decoding = family_doing(decode, vk::QueueFlags::VIDEO_DECODE_KHR);
    let encoding = family_doing(encode, vk::QueueFlags::VIDEO_ENCODE_KHR);
    let mut families: Vec<VideoQueueFamilyInfo> = decoding.into_iter().collect();
    families.extend(
        encoding.filter(|encoder| decoding.is_none_or(|decoder| decoder.index != encoder.index)),
    );
    if families.is_empty() {
        return None;
    }

    let mut extensions = vk::ExtensionSet::from_iter([Extension::KhrVideoQueue]);
    if decoding.is_some() {
        extensions.insert(Extension::KhrVideoDecodeQueue);
        extensions.extend(decoders.iter());
    }
    if encoding.is_some() {
        extensions.insert(Extension::KhrVideoEncodeQueue);
        extensions.extend(encoders.iter());
    }
    if has(Extension::KhrVideoMaintenance1) {
        extensions.insert(Extension::KhrVideoMaintenance1);
    }
    if offers_full_chroma(instance, physical, offered) {
        extensions.insert(Extension::ExtYcbcr2plane444Formats);
    }

    Some(VideoSupport {
        extensions,
        families,
    })
}

fn offers_full_chroma(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> bool {
    if !offered.contains(Extension::ExtYcbcr2plane444Formats) {
        return false;
    }
    let mut formats = vk::PhysicalDeviceYcbcr2Plane444FormatsFeaturesEXT::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut formats);
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    formats.ycbcr2plane444_formats.get()
}
