use std::ffi::c_void;

use rikka_vulkan::vk;

use super::Gpu;

macro_rules! optional_features {
    ($($field:ident: $kind:ident = $extension:expr,)*) => {
        #[derive(Default)]
        pub(super) struct Optional {
            $($field: vk::$kind<'static>,)*
            derivatives: vk::PhysicalDeviceComputeShaderDerivativesFeaturesKHR<'static>,
        }

        impl Optional {
            pub(super) fn link(&mut self, gpu: &Gpu, next: *mut c_void) -> (*mut c_void, Vec<vk::Extension>) {
                let mut first = next;
                let mut names = Vec::new();
                $(if gpu.has_extension($extension) {
                    self.$field.p_next = first;
                    first = (&raw mut self.$field).cast();
                    names.push($extension);
                })*
                if let Some(name) = derivatives_of(gpu) {
                    self.derivatives.p_next = first;
                    first = (&raw mut self.derivatives).cast();
                    names.push(name);
                }
                (first, names)
            }
        }
    };
}

optional_features! {
    long_images: PhysicalDeviceShaderImageAtomicInt64FeaturesEXT = vk::Extension::ExtShaderImageAtomicInt64,
    barycentrics: PhysicalDeviceFragmentShaderBarycentricFeaturesKHR = vk::Extension::KhrFragmentShaderBarycentric,
    interlock: PhysicalDeviceFragmentShaderInterlockFeaturesEXT = vk::Extension::ExtFragmentShaderInterlock,
    meshes: PhysicalDeviceMeshShaderFeaturesEXT = vk::Extension::ExtMeshShader,
    structures: PhysicalDeviceAccelerationStructureFeaturesKHR = vk::Extension::KhrAccelerationStructure,
    ray_queries: PhysicalDeviceRayQueryFeaturesKHR = vk::Extension::KhrRayQuery,
    ray_pipelines: PhysicalDeviceRayTracingPipelineFeaturesKHR = vk::Extension::KhrRayTracingPipeline,
    ray_maintenance: PhysicalDeviceRayTracingMaintenance1FeaturesKHR = vk::Extension::KhrRayTracingMaintenance1,
    group_handles: PhysicalDevicePipelineLibraryGroupHandlesFeaturesKHR = vk::Extension::ExtPipelineLibraryGroupHandles,
    byte_pointers: PhysicalDeviceRawAccessChainsFeaturesNV = vk::Extension::NvRawAccessChains,
    linear_targets: PhysicalDeviceLinearColorAttachmentFeaturesNV = vk::Extension::NvLinearColorAttachment,
    libraries: PhysicalDeviceGraphicsPipelineLibraryFeaturesEXT = vk::Extension::ExtGraphicsPipelineLibrary,
    shading_rates: PhysicalDeviceFragmentShadingRateFeaturesKHR = vk::Extension::KhrFragmentShadingRate,
    depth_bias: PhysicalDeviceDepthBiasControlFeaturesEXT = vk::Extension::ExtDepthBiasControl,
}

const DERIVATIVES_OF_KHRONOS: vk::Extension = vk::Extension::KhrComputeShaderDerivatives;

fn derivatives_of(gpu: &Gpu) -> Option<vk::Extension> {
    let names = [
        DERIVATIVES_OF_KHRONOS,
        vk::Extension::NvComputeShaderDerivatives,
    ];
    names.into_iter().find(|name| gpu.has_extension(*name))
}

fn lanes_at_once(gpu: &Gpu, [least, most]: [u32; 2]) -> u32 {
    let mut of_nvidia = vk::PhysicalDeviceShaderSMBuiltinsPropertiesNV::default();
    let mut of_amd = vk::PhysicalDeviceShaderCorePropertiesAMD::default();
    let mut properties = vk::PhysicalDeviceProperties2::default();
    if gpu.has_extension(vk::Extension::NvShaderSmBuiltins) {
        properties = properties.push_next(&mut of_nvidia);
    }
    if gpu.has_extension(vk::Extension::AmdShaderCoreProperties) {
        properties = properties.push_next(&mut of_amd);
    }
    unsafe {
        gpu.instance
            .get_physical_device_properties2(gpu.physical, &mut properties);
    }
    let on_nvidia = of_nvidia.shader_sm_count * of_nvidia.shader_warps_per_sm * least;
    let on_amd = of_amd.shader_engine_count
        * of_amd.shader_arrays_per_engine_count
        * of_amd.compute_units_per_shader_array
        * of_amd.simd_per_compute_unit
        * of_amd.wavefront_size;
    on_nvidia.max(on_amd).max(most)
}

impl Optional {
    fn leave_out_replay(&mut self) {
        let off = vk::FALSE;
        self.structures.acceleration_structure_capture_replay = off;
        self.structures.acceleration_structure_host_commands = off;
        self.ray_pipelines
            .ray_tracing_pipeline_shader_group_handle_capture_replay = off;
        self.ray_pipelines
            .ray_tracing_pipeline_shader_group_handle_capture_replay_mixed = off;
    }
}

const PLAIN: [vk::Extension; 6] = [
    vk::Extension::ExtShaderStencilExport,
    vk::Extension::ExtConservativeRasterization,
    vk::Extension::KhrDeferredHostOperations,
    vk::Extension::KhrPipelineLibrary,
    vk::Extension::NvShaderSubgroupPartitioned,
    vk::Extension::ExtSampleLocations,
];

#[derive(Clone, Debug, Default)]
pub(crate) struct Abilities {
    pub(crate) has_short_numbers: bool,
    pub(crate) has_long_numbers: bool,
    pub(crate) has_long_atomics: bool,
    pub(crate) has_shared_long_atomics: bool,
    pub(crate) has_image_long_atomics: bool,
    pub(crate) has_stencil_output: bool,
    pub(crate) has_waves: bool,
    pub(crate) lanes: [u32; 2],
    pub(crate) lanes_at_once: u32,
    pub(crate) has_doubles: bool,
    pub(crate) has_logic_operations: bool,
    pub(crate) has_depth_bounds: bool,
    pub(crate) has_copy_timestamps: bool,
    pub(crate) has_depth_bias_units: bool,
    pub(crate) reads_without_format: bool,
    pub(crate) derives_as_khronos: bool,
    pub(crate) counts_without_targets: vk::SampleCountFlags,
    pub(crate) has_barycentrics: bool,
    pub(crate) has_ordered_views: bool,
    pub(crate) has_compute_derivatives: bool,
    pub(crate) has_conservative_raster: bool,
    pub(crate) has_full_coverage: bool,
    pub(crate) has_meshes: bool,
    pub(crate) has_rays: bool,
    pub(crate) has_shading_rates: bool,
    pub(crate) has_coarse_rates: bool,
    pub(crate) has_product_of_rates: bool,
    pub(crate) has_rates_with_viewports: bool,
    pub(crate) has_rates_from_meshes: bool,
    pub(crate) sample_grid: u32,
    pub(crate) rate_tile: u32,
    pub(crate) has_byte_pointers: bool,
    pub(crate) keeps_special_numbers: bool,
    pub(crate) has_sparse_volumes: bool,
    pub(crate) has_sparse_images: bool,
}

#[derive(Default)]
struct Versions {
    first: vk::PhysicalDeviceVulkan11Features<'static>,
    second: vk::PhysicalDeviceVulkan12Features<'static>,
    third: vk::PhysicalDeviceVulkan13Features<'static>,
}

trait FitsTables {
    fn fits_tables(&self) -> bool;
}

impl FitsTables for vk::PhysicalDeviceRayTracingPipelinePropertiesKHR<'_> {
    fn fits_tables(&self) -> bool {
        const IDENTIFIER_LEN: u32 = 32;
        const RECORD_STEP: u32 = 32;
        const TABLE_STEP: u32 = 64;
        const DEPTH: u32 = 31;
        self.shader_group_handle_size == IDENTIFIER_LEN
            && self.shader_group_handle_alignment <= RECORD_STEP
            && self.shader_group_base_alignment <= TABLE_STEP
            && self.max_ray_recursion_depth >= DEPTH
    }
}

impl Abilities {
    pub(crate) fn conservative_tier(&self) -> u32 {
        const WITHOUT_INNER_COVERAGE: u32 = 1;
        const WITH_INNER_COVERAGE: u32 = 3;
        match (self.has_conservative_raster, self.has_full_coverage) {
            (true, true) => WITH_INNER_COVERAGE,
            (true, false) => WITHOUT_INNER_COVERAGE,
            _ => 0,
        }
    }

    pub(super) fn query(gpu: &Gpu, optional: &mut Optional) -> (Self, Vec<vk::Extension>) {
        let mut versions = Versions::default();
        versions.first.p_next = (&raw mut versions.second).cast();
        versions.second.p_next = (&raw mut versions.third).cast();
        let (first, mut names) = optional.link(gpu, (&raw mut versions.first).cast());
        let mut all = vk::PhysicalDeviceFeatures2 {
            p_next: first,
            ..Default::default()
        };
        unsafe {
            gpu.instance
                .get_physical_device_features2(gpu.physical, &mut all);
        }
        optional.leave_out_replay();
        names.extend(PLAIN.into_iter().filter(|name| gpu.has_extension(*name)));

        let mut waves = vk::PhysicalDeviceVulkan13Properties::default();
        let mut groups = vk::PhysicalDeviceVulkan11Properties::default();
        let mut numbers = vk::PhysicalDeviceVulkan12Properties::default();
        let mut raster = vk::PhysicalDeviceConservativeRasterizationPropertiesEXT::default();
        let mut rates = vk::PhysicalDeviceFragmentShadingRatePropertiesKHR::default();
        let mut rays = vk::PhysicalDeviceRayTracingPipelinePropertiesKHR::default();
        let mut positions = vk::PhysicalDeviceSampleLocationsPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default()
            .push_next(&mut waves)
            .push_next(&mut groups)
            .push_next(&mut numbers);
        if gpu.has_extension(vk::Extension::ExtConservativeRasterization) {
            properties = properties.push_next(&mut raster);
        }
        if gpu.has_extension(vk::Extension::KhrFragmentShadingRate) {
            properties = properties.push_next(&mut rates);
        }
        if gpu.has_extension(vk::Extension::ExtSampleLocations) {
            properties = properties.push_next(&mut positions);
        }
        if gpu.has_extension(vk::Extension::KhrRayTracingPipeline) {
            properties = properties.push_next(&mut rays);
        }
        unsafe {
            gpu.instance
                .get_physical_device_properties2(gpu.physical, &mut properties);
        }
        let core = all.features;
        let Versions {
            first: _,
            second,
            third,
        } = &versions;
        let wanted_groups = vk::SubgroupFeatureFlags::BASIC
            | vk::SubgroupFeatureFlags::VOTE
            | vk::SubgroupFeatureFlags::ARITHMETIC
            | vk::SubgroupFeatureFlags::BALLOT
            | vk::SubgroupFeatureFlags::SHUFFLE
            | vk::SubgroupFeatureFlags::QUAD;
        let wanted_stages = vk::ShaderStageFlags::COMPUTE | vk::ShaderStageFlags::FRAGMENT;
        let lanes = [waves.min_subgroup_size, waves.max_subgroup_size];
        let abilities = Self {
            has_short_numbers: second.shader_float16.get()
                && core.shader_int16.get()
                && versions.first.storage_buffer16_bit_access.get(),
            has_long_numbers: core.shader_int64.get(),
            has_long_atomics: second.shader_buffer_int64_atomics.get(),
            has_shared_long_atomics: second.shader_shared_int64_atomics.get(),
            has_image_long_atomics: optional.long_images.shader_image_int64_atomics.get(),
            has_stencil_output: gpu.has_extension(vk::Extension::ExtShaderStencilExport),
            has_waves: groups.subgroup_supported_operations.contains(wanted_groups)
                && groups.subgroup_supported_stages.contains(wanted_stages)
                && third.subgroup_size_control.get()
                && third.compute_full_subgroups.get(),
            lanes,
            lanes_at_once: lanes_at_once(gpu, lanes),
            has_doubles: core.shader_float64.get(),
            has_logic_operations: core.logic_op.get(),
            has_depth_bounds: core.depth_bounds.get(),
            has_copy_timestamps: false,
            has_depth_bias_units: optional
                .depth_bias
                .least_representable_value_force_unorm_representation
                .get(),
            reads_without_format: core.shader_storage_image_read_without_format.get(),
            derives_as_khronos: derivatives_of(gpu) == Some(DERIVATIVES_OF_KHRONOS),
            counts_without_targets: gpu
                .properties
                .limits
                .framebuffer_no_attachments_sample_counts,
            has_barycentrics: optional.barycentrics.fragment_shader_barycentric.get(),
            has_ordered_views: optional.interlock.fragment_shader_pixel_interlock.get()
                && optional.interlock.fragment_shader_sample_interlock.get(),
            has_compute_derivatives: optional.derivatives.compute_derivative_group_quads.get()
                && optional.derivatives.compute_derivative_group_linear.get(),
            has_conservative_raster: gpu.has_extension(vk::Extension::ExtConservativeRasterization)
                && raster.degenerate_triangles_rasterized.get(),
            has_full_coverage: raster.fully_covered_fragment_shader_input_variable.get(),
            has_meshes: optional.meshes.mesh_shader.get() && optional.meshes.task_shader.get(),
            has_rays: optional.structures.acceleration_structure.get()
                && optional.ray_queries.ray_query.get()
                && optional.ray_pipelines.ray_tracing_pipeline.get()
                && optional
                    .ray_pipelines
                    .ray_tracing_pipeline_trace_rays_indirect
                    .get()
                && optional.ray_pipelines.ray_traversal_primitive_culling.get()
                && optional.ray_maintenance.ray_tracing_maintenance1.get()
                && optional
                    .ray_maintenance
                    .ray_tracing_pipeline_trace_rays_indirect2
                    .get()
                && optional.group_handles.pipeline_library_group_handles.get()
                && rays.fits_tables(),
            has_shading_rates: optional.shading_rates.pipeline_fragment_shading_rate.get()
                && optional.shading_rates.primitive_fragment_shading_rate.get()
                && optional
                    .shading_rates
                    .attachment_fragment_shading_rate
                    .get(),
            has_coarse_rates: rates.max_fragment_size.width >= 4
                && rates.max_fragment_size.height >= 4,
            has_product_of_rates: rates.fragment_shading_rate_non_trivial_combiner_ops.get()
                && rates.fragment_shading_rate_strict_multiply_combiner.get(),
            has_rates_with_viewports: rates
                .primitive_fragment_shading_rate_with_multiple_viewports
                .get(),
            has_rates_from_meshes: optional
                .meshes
                .primitive_fragment_shading_rate_mesh_shader
                .get(),
            sample_grid: if positions.variable_sample_locations.get() {
                let grid = positions.max_sample_location_grid_size;
                grid.width.min(grid.height).min(2)
            } else {
                0
            },
            rate_tile: rates.min_fragment_shading_rate_attachment_texel_size.width,
            has_byte_pointers: optional.byte_pointers.shader_raw_access_chains.get(),
            keeps_special_numbers: numbers.shader_signed_zero_inf_nan_preserve_float32.get(),
            has_sparse_images: core.sparse_binding.get()
                && core.sparse_residency_buffer.get()
                && core.sparse_residency_image_2d.get()
                && core.sparse_residency_aliased.get()
                && gpu
                    .properties
                    .sparse_properties
                    .residency_standard_2d_block_shape
                    .get(),
            has_sparse_volumes: core.sparse_residency_image_3d.get()
                && gpu
                    .properties
                    .sparse_properties
                    .residency_standard_3d_block_shape
                    .get(),
        };
        tracing::debug!(?abilities, "abilities");
        (abilities, names)
    }
}
