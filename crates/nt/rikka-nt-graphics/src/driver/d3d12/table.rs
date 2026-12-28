use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::driver_functions;

use super::{
    decoder, descriptor, device, feedback, fence, heap, indirect, list, pipeline, present,
    processor, query, queue, rays, resolves, root, tiles, video,
};
use crate::driver::function_table;
use crate::driver::state::{Blend, InputLayout};

macro_rules! made_once {
    ($functions:expr) => {{
        static MADE: std::sync::OnceLock<Result<Vec<u64>, rikka_nt_abi::NtStatus>> =
            std::sync::OnceLock::new();
        MADE.get_or_init(|| rikka_nt_kernel::subsystem::driver_functions($functions))
            .as_deref()
            .map_err(|status| *status)
    }};
}
pub(super) use made_once;

pub(super) fn device_functions() -> Result<&'static [u64], NtStatus> {
    static MADE: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    let make = || {
        let functions = function_table! {
        CheckFormatSupport => device::format_support,
        CheckMultisampleQualityLevels => device::sample_quality,
        GetMipPacking => tiles::packing,
        CalcPrivateElementLayoutSize => device::object_size,
        CreateElementLayout => pipeline::create_layout,
        DestroyElementLayout => pipeline::destroy_state::<InputLayout>,
        CalcPrivateBlendStateSize => device::object_size,
        CreateBlendState => pipeline::create_blend,
        DestroyBlendState => pipeline::destroy_state::<Blend>,
        CalcPrivateDepthStencilStateSize => device::object_size,
        CreateDepthStencilState => pipeline::create_depth,
        DestroyDepthStencilState => pipeline::destroy_state::<pipeline::DepthRequest>,
        CalcPrivateRasterizerStateSize => device::object_size,
        CreateRasterizerState => pipeline::create_raster,
        DestroyRasterizerState => pipeline::destroy_state::<pipeline::RasterRequest>,
        CalcPrivateShaderSize => device::object_size,
        CreateVertexShader => pipeline::create_shader,
        CreatePixelShader => pipeline::create_shader,
        CreateGeometryShader => pipeline::create_shader,
        CreateComputeShader => pipeline::create_shader,
        CalcPrivateGeometryShaderWithStreamOutput => device::object_size,
        CreateGeometryShaderWithStreamOutput => pipeline::create_capture,
        CalcPrivateTessellationShaderSize => device::object_size,
        CreateHullShader => pipeline::create_shader,
        CreateDomainShader => pipeline::create_shader,
        DestroyShader => pipeline::destroy_shader,
        CalcPrivateCommandQueueSize => device::object_size,
        CreateCommandQueue => queue::create,
        DestroyCommandQueue => queue::destroy,
        CalcPrivateCommandPoolSize => device::object_size,
        CreateCommandPool => list::create_pool,
        DestroyCommandPool => list::destroy_pool,
        ResetCommandPool => list::reset_pool,
        CalcPrivatePipelineStateSize => device::object_size,
        CreatePipelineState => pipeline::create,
        DestroyPipelineState => pipeline::destroy,
        CalcPrivateCommandListSize => device::object_size,
        CreateCommandList => list::create,
        DestroyCommandList => list::destroy,
        CalcPrivateFenceSize => device::object_size,
        CreateFence => fence::create,
        DestroyFence => fence::destroy,
        CalcPrivateDescriptorHeapSize => device::object_size,
        CreateDescriptorHeap => descriptor::create,
        DestroyDescriptorHeap => descriptor::destroy,
        GetDescriptorSizeInBytes => descriptor::step,
        GetCPUDescriptorHandleForHeapStart => descriptor::start,
        GetGPUDescriptorHandleForHeapStart => descriptor::start,
        CreateShaderResourceView => descriptor::create_shader_view,
        CreateConstantBufferView => descriptor::create_constant_view,
        CreateSampler => descriptor::create_sampler,
        CreateUnorderedAccessView => descriptor::create_unordered_view,
        CreateRenderTargetView => descriptor::create_target_view,
        CreateDepthStencilView => descriptor::create_depth_view,
        CalcPrivateRootSignatureSize => device::object_size,
        CreateRootSignature => root::create,
        DestroyRootSignature => root::destroy,
        MapHeap => heap::map,
        UnmapHeap => heap::unmap,
        CalcPrivateHeapAndResourceSizes => heap::sizes,
        CreateHeapAndResource => heap::create,
        DestroyHeapAndResource => heap::destroy,
        MakeResident => device::make_resident,
        Evict => device::evict,
        CalcPrivateOpenedHeapAndResourceSizes => heap::opened_sizes,
        OpenHeapAndResource => heap::open,
        CopyDescriptors => descriptor::copy_ranges,
        CopyDescriptorsSimple => descriptor::copy_simple,
        CalcPrivateQueryHeapSize => device::object_size,
        CreateQueryHeap => query::create,
        DestroyQueryHeap => query::destroy,
        CalcPrivateCommandSignatureSize => device::object_size,
        CreateCommandSignature => indirect::create,
        DestroyCommandSignature => indirect::destroy,
        CheckResourceVirtualAddress => heap::address,
        CheckResourceAllocationInfo => heap::allocation_information,
        CheckSubresourceInfo => heap::part_information,
        CheckExistingResourceAllocationInfo => heap::existing_allocation_information,
        OfferResources,
        ReclaimResources,
        GetImplicitPhysicalAdapterMask => device::node_mask,
        GetPresentPrivateDriverDataSize => device::nothing_private,
        QueryNodeMap => device::node_map,
        RetrieveShaderComment,
        CheckResourceAllocationHandle => heap::allocation_handle,
        CalcPrivatePipelineLibrarySize,
        CreatePipelineLibrary,
        DestroyPipelineLibrary,
        AddPipelineStateToLibrary,
        CalcSerializedLibrarySize,
        SerializeLibrary,
        GetDebugAllocationInfo,
        CalcPrivateCommandRecorderSize => device::object_size,
        CreateCommandRecorder => list::create_recorder,
        DestroyCommandRecorder => list::destroy_recorder,
        CommandRecorderSetCommandPoolAsTarget => list::set_recorder_pool,
        CalcPrivateSchedulingGroupSize,
        CreateSchedulingGroup,
        DestroySchedulingGroup,
        EnumerateMetaCommands,
        EnumerateMetaCommandParameters,
        CalcPrivateMetaCommandSize,
        CreateMetaCommand,
        DestroyMetaCommand,
        GetMetaCommandRequiredParameterInfo,
        CalcPrivateStateObjectSize => device::object_size,
        CreateStateObject => rays::create,
        DestroyStateObject => rays::destroy,
        GetRaytracingAccelerationStructurePrebuildInfo => rays::sizes,
        CheckDriverMatchingIdentifier => rays::check_origin,
        GetShaderIdentifier => rays::identifier,
        GetShaderStackSize => rays::shader_stack,
        GetPipelineStackSize => rays::stack,
        SetPipelineStackSize => rays::set_stack,
        SetBackgroundProcessingMode,
        CalcPrivateAddToStateObjectSize => device::object_size,
        AddToStateObject => rays::add,
        CreateSamplerFeedbackUnorderedAccessView => feedback::create_view,
        CreateAmplificationShader => pipeline::create_shader,
        CreateMeshShader => pipeline::create_shader,
        CalcPrivateMeshShaderSize => device::object_size,
        ImplicitShaderCacheControl,
        GetProgramIdentifier,
        GetWorkGraphMemoryRequirements,
        };
        let mut made = driver_functions(functions)?;
        let copy = functions
            .iter()
            .position(|function| function.name == "CopyDescriptorsSimple");
        if let Some(index) = copy {
            made[index] = descriptor::quick_copy(made[index]);
        }
        Ok(made)
    };
    MADE.get_or_init(make).as_deref().map_err(|status| *status)
}

pub(super) fn list_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        CloseCommandList => list::close,
        ResetCommandList => list::reset,
        DrawInstanced => list::draw,
        DrawIndexedInstanced => list::draw_indexed,
        Dispatch => list::dispatch,
        ClearUnorderedAccessViewUint => list::clear_unordered_view::<true>,
        ClearUnorderedAccessViewFloat => list::clear_unordered_view::<false>,
        ClearRenderTargetView => list::clear_target,
        ClearDepthStencilView(3) => list::clear_depth,
        DiscardResource => list::discard,
        CopyTextureRegion => list::copy_texels,
        ResourceCopy => list::copy_resource,
        CopyTiles => list::copy_tiles,
        CopyBufferRegion => list::copy_bytes,
        ResourceResolveSubresource => resolves::resolve,
        ExecuteBundle => list::run_bundle,
        ExecuteIndirect => list::execute_indirect,
        ResourceBarrier,
        Blt,
        Present => present::present,
        BeginQuery => list::begin_query,
        EndQuery => list::end_query,
        ResolveQueryData => list::resolve_queries,
        SetPredication => list::set_predicate,
        IaSetTopology => list::set_topology,
        RsSetViewports => list::set_viewports,
        RsSetScissorRects => list::set_scissors,
        OmSetBlendFactor => list::set_blend_factor,
        OmSetStencilRef => list::set_stencil_reference,
        SetPipelineState => list::set_pipeline,
        SetDescriptorHeaps => list::set_heaps,
        SetComputeRootSignature => list::set_root::<true>,
        SetGraphicsRootSignature => list::set_root::<false>,
        SetComputeRootDescriptorTable => list::set_table::<true>,
        SetGraphicsRootDescriptorTable => list::set_table::<false>,
        SetComputeRoot32BitConstant => list::set_constant::<true>,
        SetGraphicsRoot32BitConstant => list::set_constant::<false>,
        SetComputeRoot32BitConstants => list::set_constants::<true>,
        SetGraphicsRoot32BitConstants => list::set_constants::<false>,
        SetComputeRootConstantBufferView => list::set_view::<true>,
        SetGraphicsRootConstantBufferView => list::set_view::<false>,
        SetComputeRootShaderResourceView => list::set_view::<true>,
        SetGraphicsRootShaderResourceView => list::set_view::<false>,
        SetComputeRootUnorderedAccessView => list::set_view::<true>,
        SetGraphicsRootUnorderedAccessView => list::set_view::<false>,
        IASetIndexBuffer => list::set_indices,
        IASetVertexBuffers => list::set_vertices,
        SOSetTargets => list::set_streams,
        OMSetRenderTargets => list::set_targets,
        SetMarker => list::nothing,
        ClearRootArguments => list::nothing,
        AtomicCopyBufferRegion => list::copy_bytes,
        OMSetDepthBounds(1, 2) => list::set_depth_bounds,
        SetSamplePositions => list::set_positions,
        ResourceResolveSubresourceRegion => resolves::resolve_region,
        SetProtectedResourceSession => list::nothing,
        WriteBufferImmediate => list::write_immediates,
        SetViewInstanceMask => list::nothing,
        InitializeMetaCommand,
        ExecuteMetaCommand,
        BuildRaytracingAccelerationStructure => rays::build,
        EmitRaytracingAccelerationStructurePostbuildInfo => rays::measure,
        CopyRaytracingAccelerationStructure => rays::copy,
        SetPipelineState1 => rays::set_state,
        DispatchRays => rays::dispatch,
        RSSetShadingRate => list::set_rate,
        RSSetShadingRateImage => list::set_rate_image,
        DispatchMesh => list::dispatch_meshes,
        Barrier => list::order,
        OmSetAlphaBlendFactor(1) => list::set_alpha_factor,
        OmSetFrontAndBackStencilRef => list::set_stencil_references,
        RSSetDepthBias(1, 2, 3) => list::set_depth_bias,
        IASetIndexBufferStripCutValue,
        SetProgram,
        DispatchGraph,
    })
}

pub(super) fn queue_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        ExecuteCommandLists => queue::execute,
        Unused,
        UnusedToo,
        UpdateTileMappings => queue::map_tiles,
        CopyTileMappings => queue::copy_mappings,
        SignalFence => queue::signal,
        WaitForFence => queue::wait,
    })
}

pub(super) fn feature_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        GetSupportedExtendedFeatures => device::features,
        GetSupportedExtendedFeatureVersions => device::feature_versions,
        EnableExtendedFeature => device::enable_feature,
        SetExtendedFeatureCallbacks => device::set_feature_callbacks,
    })
}

pub(super) fn video_queue_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        ExecuteCommandLists => queue::execute,
        UpdateTileMappings => queue::map_tiles,
        CopyTileMappings => queue::copy_mappings,
        SignalFence => queue::signal,
        WaitForFence => queue::wait,
    })
}

pub(super) fn video_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        GetCaps => video::capabilities,
        CalcPrivateVideoDecoderSize => device::object_size,
        CreateVideoDecoder => decoder::create,
        DestroyVideoDecoder => decoder::destroy,
        CalcPrivateVideoDecoderHeapSize => device::object_size,
        CreateVideoDecoderHeap => decoder::create_heap,
        DestroyVideoDecoderHeap => decoder::destroy_heap,
        CalcPrivateVideoProcessorSize => device::object_size,
        CreateVideoProcessor => processor::create,
        DestroyVideoProcessor => processor::destroy,
        CalcPrivateVideoMotionEstimatorSize,
        CreateVideoMotionEstimator,
        DestroyVideoMotionEstimator,
        CalcPrivateVideoMotionVectorHeapSize,
        CreateVideoMotionVectorHeap,
        DestroyVideoMotionVectorHeap,
        CalcPrivateVideoExtensionCommandSize,
        CreateVideoExtensionCommand,
        DestroyVideoExtensionCommand,
        ExecuteDeviceVideoExtensionCommand,
        CalcPrivateVideoEncoderSize,
        CreateVideoEncoder,
        DestroyVideoEncoder,
        CalcPrivateVideoEncoderHeapSize,
        CreateVideoEncoderHeap,
        DestroyVideoEncoderHeap,
    })
}

pub(super) fn decode_list_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        CloseCommandList => list::close,
        ResetCommandList => list::reset,
        DiscardResource => list::discard,
        SetMarker => list::nothing,
        SetPredication => list::set_predicate,
        BeginQuery => list::begin_query,
        EndQuery => list::end_query,
        ResolveQueryData => list::resolve_queries,
        ResourceBarrier,
        DecodeFrame => decoder::decode,
        SetProtectedResourceSession => list::nothing,
        WriteBufferImmediate => list::write_immediates,
        InitializeVideoExtensionCommand,
        ExecuteVideoExtensionCommand,
        Barrier => list::order,
    })
}

pub(super) fn process_list_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        CloseCommandList => list::close,
        ResetCommandList => list::reset,
        DiscardResource => list::discard,
        SetMarker => list::nothing,
        SetPredication => list::set_predicate,
        BeginQuery => list::begin_query,
        EndQuery => list::end_query,
        ResolveQueryData => list::resolve_queries,
        ResourceBarrier,
        ProcessFrames => processor::process,
        SetProtectedResourceSession => list::nothing,
        WriteBufferImmediate => list::write_immediates,
        InitializeVideoExtensionCommand,
        ExecuteVideoExtensionCommand,
        Barrier => list::order,
    })
}

pub(super) fn encode_list_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        CloseCommandList => list::close,
        ResetCommandList => list::reset,
        DiscardResource => list::discard,
        SetMarker => list::nothing,
        SetPredication => list::set_predicate,
        BeginQuery => list::begin_query,
        EndQuery => list::end_query,
        ResolveQueryData => list::resolve_queries,
        ResourceBarrier,
        EstimateMotion,
        SetProtectedResourceSession => list::nothing,
        WriteBufferImmediate => list::write_immediates,
        ResolveVideoMotionVectorHeap,
        InitializeVideoExtensionCommand,
        ExecuteVideoExtensionCommand,
        ResolveEncoderOutputMetadata,
        EncodeFrame,
        Barrier => list::order,
    })
}

pub(super) fn dxgi_functions() -> Result<&'static [u64], NtStatus> {
    made_once!(function_table! {
        Present,
        GetGammaCaps,
        SetDisplayMode,
        SetResourcePriority,
        QueryResourceResidency,
        RotateResourceIdentities,
        Blt,
        ResolveSharedResource,
        Blt1,
        OfferResources,
        ReclaimResources,
        GetMultiplaneOverlayCaps,
        GetMultiplaneOverlayGroupCaps,
        Reserved1,
        PresentMultiplaneOverlay,
        Reserved2,
        Present1,
        CheckPresentDurationSupport,
    })
}
