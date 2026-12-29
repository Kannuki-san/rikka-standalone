use std::ffi::{CStr, CString, c_void};

use ash::{ext, khr, vk};

pub(super) const EXTENSIONS: [&CStr; 19] = [
    ext::mutable_descriptor_type::NAME,
    ext::extended_dynamic_state2::NAME,
    ext::extended_dynamic_state3::NAME,
    ext::vertex_input_dynamic_state::NAME,
    ext::shader_object::NAME,
    ext::descriptor_buffer::NAME,
    ext::robustness2::NAME,
    ext::custom_border_color::NAME,
    ext::transform_feedback::NAME,
    ext::depth_clip_enable::NAME,
    ext::vertex_attribute_divisor::NAME,
    ext::conditional_rendering::NAME,
    ext::image_drm_format_modifier::NAME,
    ext::external_memory_dma_buf::NAME,
    ext::queue_family_foreign::NAME,
    khr::external_memory_fd::NAME,
    khr::external_semaphore_fd::NAME,
    khr::maintenance5::NAME,
    khr::push_descriptor::NAME,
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

            fn asked(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Self {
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

            fn missing(&self) -> Vec<&'static str> {
                let known = [$($((stringify!($feature), self.$part.$feature),)*)*];
                let missing = known.into_iter().filter(|(_, has)| *has == vk::FALSE);
                missing.map(|(name, _)| name).collect()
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
        descriptor_binding_variable_descriptor_count,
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
    shader_objects: PhysicalDeviceShaderObjectFeaturesEXT {
        shader_object,
    }
    descriptor_buffers: PhysicalDeviceDescriptorBufferFeaturesEXT {
        descriptor_buffer,
    }
    mutable: PhysicalDeviceMutableDescriptorTypeFeaturesEXT {
        mutable_descriptor_type,
    }
    robustness: PhysicalDeviceRobustness2FeaturesEXT {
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
    divisors: PhysicalDeviceVertexAttributeDivisorFeaturesEXT {
        vertex_attribute_instance_rate_divisor,
        vertex_attribute_instance_rate_zero_divisor,
    }
    maintenance: PhysicalDeviceMaintenance5FeaturesKHR {
        maintenance5,
    }
}

pub(super) fn missing(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    extensions: &[CString],
) -> Vec<String> {
    let is_missing = |name: &&CStr| !extensions.iter().any(|known| known.as_c_str() == *name);
    let missing = EXTENSIONS.into_iter().filter(is_missing);
    let missing: Vec<_> = missing
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    if !missing.is_empty() {
        return missing;
    }
    let features = Needed::asked(instance, physical).missing();
    features.into_iter().map(str::to_owned).collect()
}
