use std::sync::{Arc, OnceLock};

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{
    Argument as _, CONTROL_LEN, DriverFunction, Width, driver_functions, postponing_functions,
};

use super::calls::{self, DeviceState};
use super::hints;
use super::order::order;
use super::present::{self, Presenter};
use super::sharing::{self, Sharing, Turn};
use super::video;
use super::{function_table, result};
use crate::driver::cubin;
use crate::driver::fields::{Address, Request, requests, write_table};
use crate::driver::slot::{SLOT_LEN, Slot};
use crate::gpu::Device;

requests! {
    CreateDevice {
        runtime_device: Address,
        interface: u32,
        version: u32,
        kernel_callbacks: Address,
        functions: Address,
        device: Address,
        dxgi_callbacks: Address,
        dxgi_functions: Address,
        runtime_core: Address,
        core_callbacks: Address,
        flags: u32,
        retrieve: Address,
    }
}

pub(in crate::driver) fn device_size(_adapter: u64, _request: u64) -> u64 {
    SLOT_LEN + CONTROL_LEN
}

pub(in crate::driver) fn create_device(_adapter: u64, request: Request<CreateDevice>) -> u32 {
    let done = || {
        let asked = request.read()?;
        let device = Device::current().ok_or(NtStatus::NOT_FOUND)?;
        let state = DeviceState::new(
            device,
            asked.device.0,
            asked.runtime_core.0,
            asked.core_callbacks.0,
            Presenter::new(
                asked.runtime_device.0,
                asked.kernel_callbacks.0,
                asked.dxgi_callbacks.0,
            )?,
            Sharing::new(asked.runtime_device.0, asked.kernel_callbacks.0)?,
        )?;
        let context = state.context;
        let owner = Slot::<DeviceState>::from_raw(asked.device.0);
        owner.put(Some(Box::new(state)))?;
        crate::schedule::attach(context, Arc::new(Turn(owner)));
        write_table(asked.functions.0, device_functions()?)?;
        if asked.retrieve.0 != 0 {
            write_table(asked.retrieve.0, video_functions()?)?;
        }
        write_table(asked.dxgi_functions.0, dxgi_functions()?)
    };
    match done() {
        Ok(()) => result::OK,
        Err(status) => {
            tracing::error!(%status, "failed to create device");
            result::FAILED
        }
    }
}

pub(super) fn table(
    made: &'static OnceLock<Result<Vec<u64>, NtStatus>>,
    make: impl FnOnce(&[DriverFunction]) -> Result<Vec<u64>, NtStatus>,
    functions: &[DriverFunction],
) -> Result<&'static [u64], NtStatus> {
    made.get_or_init(|| make(functions))
        .as_deref()
        .map_err(|status| *status)
}

fn video_functions() -> Result<&'static [u64], NtStatus> {
    static MADE: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    table(
        &MADE,
        driver_functions,
        function_table! {
            RetrieveSubObject => video::retrieve,
        },
    )
}

fn dxgi_functions() -> Result<&'static [u64], NtStatus> {
    static MADE: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    table(
        &MADE,
        driver_functions,
        function_table! {
            Present => present::present,
            GetGammaCaps[1],
            SetDisplayMode => present::accept,
            SetResourcePriority => cubin::set_priority,
            QueryResourceResidency[1],
            RotateResourceIdentities => present::accept,
            Blt => present::copy,
            ResolveSharedResource => sharing::hand_on,
            Blt1 => present::copy_area,
            OfferResources => present::accept,
            ReclaimResources => present::accept,
            GetMultiplaneOverlayCaps[1],
            GetMultiplaneOverlayGroupCaps[1],
            Reserved1[1],
            PresentMultiplaneOverlay[1],
            Reserved2[1],
            Present1 => present::present_several,
            CheckPresentDurationSupport[1],
        },
    )
}

fn device_functions() -> Result<&'static [u64], NtStatus> {
    static MADE: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    let make = |functions: &_| match Width::of_process() {
        Width::Narrow => postponing_functions(functions, order, calls::settle),
        Width::Wide => driver_functions(functions),
    };
    table(
        &MADE,
        make,
        function_table! {
                DefaultConstantBufferUpdateSubresourceUP => calls::update,
                VsSetConstantBuffers => calls::set_constants::<0>,
                PsSetShaderResources => calls::set_resources::<4>,
                PsSetShader => calls::set_shader::<4>,
                PsSetSamplers => calls::set_samplers::<4>,
                VsSetShader => calls::set_shader::<0>,
                DrawIndexed => calls::draw_indexed,
                Draw => calls::draw,
                DynamicIABufferMapNoOverwrite => calls::map_resource,
                DynamicIABufferUnmap => calls::unmap_resource,
                DynamicConstantBufferMapDiscard => calls::map_resource,
                DynamicIABufferMapDiscard => calls::map_resource,
                DynamicConstantBufferUnmap => calls::unmap_resource,
                PsSetConstantBuffers => calls::set_constants::<4>,
                IaSetInputLayout => calls::set_layout,
                IaSetVertexBuffers => calls::set_vertices,
                IaSetIndexBuffer => calls::set_indices,
                DrawIndexedInstanced => calls::draw_indexed_instanced,
                DrawInstanced => calls::draw_instanced,
                DynamicResourceMapDiscard => calls::map_resource,
                DynamicResourceUnmap => calls::unmap_resource,
                GsSetConstantBuffers => calls::set_constants::<3>,
                GsSetShader => calls::set_shader::<3>,
                IaSetTopology => calls::set_topology,
                StagingResourceMap => calls::map_resource,
                StagingResourceUnmap => calls::unmap_resource,
                VsSetShaderResources => calls::set_resources::<0>,
                VsSetSamplers => calls::set_samplers::<0>,
                GsSetShaderResources => calls::set_resources::<3>,
                GsSetSamplers => calls::set_samplers::<3>,
                SetRenderTargets => calls::set_targets,
                ShaderResourceViewReadAfterWriteHazard => hints::view_hazard,
                ResourceReadAfterWriteHazard => hints::resource_hazard,
                SetBlendState => calls::set_blend,
                SetDepthStencilState => calls::set_depth_state,
                SetRasterizerState => calls::set_raster,
                QueryEnd => calls::end_query,
                QueryBegin => calls::begin_query,
                ResourceCopyRegion => calls::copy_region,
                ResourceUpdateSubresourceUP => calls::update,
                SoSetTargets => calls::set_streams,
                DrawAuto => calls::draw_captured,
                SetViewports => calls::set_viewports,
                SetScissorRects => calls::set_scissors,
                ClearRenderTargetView => calls::clear_target,
                ClearDepthStencilView(3) => calls::clear_depth,
                SetPredication => calls::set_predicate,
                QueryGetData => calls::query_data,
                Flush => calls::flush,
                GenMips => calls::make_levels,
                ResourceCopy => calls::copy,
                ResourceResolveSubresource => calls::resolve,
                ResourceMap => calls::map_resource,
                ResourceUnmap => calls::unmap_resource,
                ResourceIsStagingBusy => calls::is_busy,
                RelocateDeviceFuncs[2],
                CalcPrivateResourceSize => calls::resource_size,
                CalcPrivateOpenedResourceSize => calls::resource_size,
                CreateResource => calls::create_resource,
                OpenResource => sharing::open_resource,
                DestroyResource => calls::destroy_resource,
                CalcPrivateShaderResourceViewSize => calls::object_size,
                CreateShaderResourceView => calls::create_shader_view,
                DestroyShaderResourceView => calls::destroy_shader_view,
                CalcPrivateRenderTargetViewSize => calls::object_size,
                CreateRenderTargetView => calls::create_target_view,
                DestroyRenderTargetView => calls::destroy_target_view,
                CalcPrivateDepthStencilViewSize => calls::object_size,
                CreateDepthStencilView => calls::create_depth_view,
                DestroyDepthStencilView => calls::destroy_target_view,
                CalcPrivateElementLayoutSize => calls::object_size,
                CreateElementLayout => calls::create_layout,
                DestroyElementLayout => calls::destroy_layout,
                CalcPrivateBlendStateSize => calls::object_size,
                CreateBlendState => calls::create_blend,
                DestroyBlendState => calls::destroy_blend,
                CalcPrivateDepthStencilStateSize => calls::object_size,
                CreateDepthStencilState => calls::create_depth_state,
                DestroyDepthStencilState => calls::destroy_depth_state,
                CalcPrivateRasterizerStateSize => calls::object_size,
                CreateRasterizerState => calls::create_raster,
                DestroyRasterizerState => calls::destroy_raster,
                CalcPrivateShaderSize => calls::shader_size,
                CreateVertexShader => calls::create_shader,
                CreateGeometryShader => calls::create_shader,
                CreatePixelShader => calls::create_shader,
                CalcPrivateGeometryShaderWithStreamOutput => calls::shader_size,
                CreateGeometryShaderWithStreamOutput => calls::create_stream_shader,
                DestroyShader => calls::destroy_shader,
                CalcPrivateSamplerSize => calls::object_size,
                CreateSampler => calls::create_sampler,
                DestroySampler => calls::destroy_sampler,
                CalcPrivateQuerySize => calls::object_size,
                CreateQuery => calls::create_query,
                DestroyQuery => calls::destroy_query,
                CheckFormatSupport => calls::format_support,
                CheckMultisampleQualityLevels => calls::sample_quality,
                CheckCounterInfo => calls::counter_information,
                CheckCounter[10],
                DestroyDevice => calls::destroy_device,
                SetTextFilterSize => hints::text_filter_size,
                ResourceConvert => calls::copy,
                ResourceConvertRegion => calls::copy_region,
                DrawIndexedInstancedIndirect => calls::draw_indirect::<true>,
                DrawInstancedIndirect => calls::draw_indirect::<false>,
                CommandListExecute[2],
                HsSetShaderResources => calls::set_resources::<1>,
                HsSetShader => calls::set_shader::<1>,
                HsSetSamplers => calls::set_samplers::<1>,
                HsSetConstantBuffers => calls::set_constants::<1>,
                DsSetShaderResources => calls::set_resources::<2>,
                DsSetShader => calls::set_shader::<2>,
                DsSetSamplers => calls::set_samplers::<2>,
                DsSetConstantBuffers => calls::set_constants::<2>,
                CreateHullShader => calls::create_patch_shader,
                CreateDomainShader => calls::create_patch_shader,
                CheckDeferredContextHandleSizes => calls::deferred_handle_sizes,
                CalcDeferredContextHandleSize[3],
                CalcPrivateDeferredContextSize[2],
                CreateDeferredContext[2],
                AbandonCommandList[1],
                CalcPrivateCommandListSize[2],
                CreateCommandList[4],
                DestroyCommandList[2],
                CalcPrivateTessellationShaderSize => calls::shader_size,
                PsSetShaderWithIfaces => calls::set_shader_with_classes::<4>,
                VsSetShaderWithIfaces => calls::set_shader_with_classes::<0>,
                GsSetShaderWithIfaces => calls::set_shader_with_classes::<3>,
                HsSetShaderWithIfaces => calls::set_shader_with_classes::<1>,
                DsSetShaderWithIfaces => calls::set_shader_with_classes::<2>,
                CsSetShaderWithIfaces => calls::set_shader_with_classes::<5>,
                CreateComputeShader => calls::create_compute_shader,
                CsSetShader => calls::set_shader::<5>,
                CsSetShaderResources => calls::set_resources::<5>,
                CsSetSamplers => calls::set_samplers::<5>,
                CsSetConstantBuffers => calls::set_constants::<5>,
                CalcPrivateUnorderedAccessViewSize => calls::object_size,
                CreateUnorderedAccessView => calls::create_unordered_view,
                DestroyUnorderedAccessView => calls::destroy_shader_view,
                ClearUnorderedAccessViewUint => calls::clear_unordered,
                ClearUnorderedAccessViewFloat => calls::clear_unordered,
                CsSetUnorderedAccessViews => calls::set_unordered,
                Dispatch => calls::dispatch,
                DispatchIndirect => calls::dispatch_indirect,
                SetResourceMinLOD(2) => hints::min_lod,
                CopyStructureCount => calls::copy_count,
                RecycleCommandList[2],
                RecycleCreateCommandList[4],
                RecycleCreateDeferredContext[2],
                RecycleDestroyCommandList[2],
                Discard => hints::discard,
                AssignDebugBinary => hints::debug_binary,
                DynamicConstantBufferMapNoOverwrite => calls::map_resource,
                CheckDirectFlipSupport[5],
                ClearView => calls::clear_view,
                UpdateTileMappings[11],
                CopyTileMappings[7],
                CopyTiles[8],
                UpdateTiles[6],
                TiledResourceBarrier[5],
                GetMipPacking[4],
                ResizeTilePool[4],
                SetMarker => hints::marker,
                SetMarkerMode => hints::marker_mode,
                SetHardwareProtection => hints::protect,
                GetResourceLayout => hints::layout,
                RetrieveShaderComment => hints::shader_comment,
                SetHardwareProtectionState => hints::protect_all,
                AcquireResource => calls::acquire,
                ReleaseResource => calls::release,
        },
    )
}
