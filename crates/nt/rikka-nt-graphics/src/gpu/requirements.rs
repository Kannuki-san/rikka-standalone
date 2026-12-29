use std::ffi::c_void;

use rikka_vulkan::vk;

use super::Heaps;

pub(super) const EXTENSIONS: [vk::Extension; 16] = [
    vk::Extension::ExtExtendedDynamicState2,
    vk::Extension::ExtExtendedDynamicState3,
    vk::Extension::ExtVertexInputDynamicState,
    vk::Extension::ExtShaderObject,
    vk::Extension::ExtDescriptorHeap,
    vk::Extension::ExtRobustness2,
    vk::Extension::ExtCustomBorderColor,
    vk::Extension::ExtTransformFeedback,
    vk::Extension::ExtDepthClipEnable,
    vk::Extension::ExtConditionalRendering,
    vk::Extension::ExtImageDrmFormatModifier,
    vk::Extension::ExtExternalMemoryDmaBuf,
    vk::Extension::ExtQueueFamilyForeign,
    vk::Extension::KhrExternalMemoryFd,
    vk::Extension::KhrExternalSemaphoreFd,
    vk::Extension::KhrDeviceAddressCommands,
];

macro_rules! needed_features {
    ($($part:ident: $kind:ident { $($feature:ident,)* })*) => {
        pub(super) struct Needed {
            $(pub(super) $part: vk::$kind<'static>,)*
        }

        impl Needed {
            pub(super) fn turned_on() -> Self {
                Self {
                    $($part: vk::$kind {
                        $($feature: vk::TRUE,)*
                        ..Default::default()
                    },)*
                }
            }

            fn asked(instance: &rikka_vulkan::Instance, physical: vk::PhysicalDevice) -> Self {
                let mut needed = Self {
                    $($part: vk::$kind::default(),)*
                };
                let mut all = vk::PhysicalDeviceFeatures2 {
                    p_next: needed.link(std::ptr::null_mut()),
                    ..Default::default()
                };
                unsafe { instance.get_physical_device_features2(physical, &mut all) };
                needed
            }

            pub(super) fn link(&mut self, next: *mut c_void) -> *mut c_void {
                let mut first = next;
                $(
                    self.$part.p_next = first;
                    first = (&raw mut self.$part).cast();
                )*
                first
            }

            fn missing_from(&self, offered: &Self) -> Vec<&'static str> {
                let mut missing = Vec::new();
                $(missing.extend(self.$part.missing_from(&offered.$part));)*
                missing
            }
        }
    };
}

needed_features! {
    first: PhysicalDeviceVulkan11Features {
        shader_draw_parameters,
        sampler_ycbcr_conversion,
        multiview,
    }
    second: PhysicalDeviceVulkan12Features {
        timeline_semaphore,
        buffer_device_address,
        sampler_mirror_clamp_to_edge,
        sampler_filter_minmax,
        shader_output_layer,
        shader_output_viewport_index,
        host_query_reset,
        draw_indirect_count,
        scalar_block_layout,
        descriptor_indexing,
        runtime_descriptor_array,
        shader_uniform_buffer_array_non_uniform_indexing,
        shader_sampled_image_array_non_uniform_indexing,
        shader_storage_buffer_array_non_uniform_indexing,
        shader_storage_image_array_non_uniform_indexing,
        shader_uniform_texel_buffer_array_non_uniform_indexing,
        shader_storage_texel_buffer_array_non_uniform_indexing,
    }
    third: PhysicalDeviceVulkan13Features {
        dynamic_rendering,
        synchronization2,
        maintenance4,
        robust_image_access,
        shader_integer_dot_product,
        shader_demote_to_helper_invocation,
    }
    fourth: PhysicalDeviceVulkan14Features {
        maintenance5,
        vertex_attribute_instance_rate_divisor,
        vertex_attribute_instance_rate_zero_divisor,
    }
    shader_objects: PhysicalDeviceShaderObjectFeaturesEXT {
        shader_object,
    }
    descriptor_heaps: PhysicalDeviceDescriptorHeapFeaturesEXT {
        descriptor_heap,
    }
    addressing: PhysicalDeviceDeviceAddressCommandsFeaturesKHR {
        device_address_commands,
    }
    robustness: PhysicalDeviceRobustness2FeaturesKHR {
        robust_buffer_access2,
        robust_image_access2,
        null_descriptor,
    }
    borders: PhysicalDeviceCustomBorderColorFeaturesEXT {
        custom_border_colors,
        custom_border_color_without_format,
    }
    streams: PhysicalDeviceTransformFeedbackFeaturesEXT {
        transform_feedback,
        geometry_streams,
    }
    conditions: PhysicalDeviceConditionalRenderingFeaturesEXT {
        conditional_rendering,
    }
    clips: PhysicalDeviceDepthClipEnableFeaturesEXT {
        depth_clip_enable,
    }
}

pub(super) fn missing(
    instance: &rikka_vulkan::Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> Vec<String> {
    let missing = EXTENSIONS
        .into_iter()
        .filter(|name| !offered.contains(*name));
    let missing: Vec<_> = missing
        .map(|name| name.name().to_string_lossy().into_owned())
        .collect();
    if !missing.is_empty() {
        return missing;
    }
    let features = Needed::turned_on().missing_from(&Needed::asked(instance, physical));
    let heaps = Heaps::missing_from(instance, physical);
    { features.into_iter().chain(heaps) }
        .map(str::to_owned)
        .collect()
}
