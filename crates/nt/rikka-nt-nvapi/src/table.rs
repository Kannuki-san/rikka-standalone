use std::collections::HashMap;
use std::sync::OnceLock;

use rikka_nt_kernel::subsystem::{
    Answer, DriverFunction, Library, LibraryFunction, Service as _, driver_functions,
};

use crate::status::Status;
use crate::{cores, direct3d, display, general, gpu, machine, pace, profiles};

struct Function {
    identifier: u32,
    answering: DriverFunction,
}

macro_rules! functions {
    ($($identifier:literal $name:ident => $($part:ident)::+($($argument:ident),*),)*) => {
        vec![$(Function {
            identifier: $identifier,
            answering: DriverFunction {
                name: stringify!($name),
                answer: Answer::Kernel(
                    (|$($argument),*| Status::from($($part)::+($($argument),*))).c_entry(),
                ),
                floats: &[],
            },
        }),*]
    };
}

fn table() -> Vec<Function> {
    functions! {
        0x0150_e828 NvAPI_Initialize => machine::initialize(),
        0xd22b_dd7e NvAPI_Unload => machine::unload(),
        0x6c2d_048c NvAPI_GetErrorMessage => general::error_message(status, to),
        0x0105_3fa5 NvAPI_GetInterfaceVersionString => general::interface_version(to),
        0x2926_aaad NvAPI_SYS_GetDriverAndBranchVersion => general::driver_and_branch(version, branch),
        0xf951_a4d1 NvAPI_GetDisplayDriverVersion => general::display_driver(display, to),
        0x721f_aceb NvAPI_SYS_GetDisplayDriverInfo => general::driver_info(to),

        0xe5ac_921f NvAPI_EnumPhysicalGPUs => gpu::physical_gpus(to, count),
        0x48b3_ea59 NvAPI_EnumLogicalGPUs => gpu::logical_gpus(to, count),
        0x34ef_9506 NvAPI_GetPhysicalGPUsFromDisplay => gpu::physical_of_display(display, to, count),
        0xaea3_fa32 NvAPI_GetPhysicalGPUsFromLogicalGPU => gpu::physical_of_logical(gpu, to, count),
        0xee13_70cf NvAPI_GetLogicalGPUFromDisplay => gpu::logical_of_display(display, to),
        0xadd6_04d1 NvAPI_GetLogicalGPUFromPhysicalGPU => gpu::logical_of_physical(gpu, to),
        0x6533_ea3e NvAPI_GetGPUIDfromPhysicalGPU => gpu::number(gpu, to),
        0x5380_ad1a NvAPI_GetPhysicalGPUFromGPUID => gpu::physical_of_number(number, to),
        0xceee_8e9f NvAPI_GPU_GetFullName => gpu::full_name(gpu, to),
        0x2ddf_b66e NvAPI_GPU_GetPCIIdentifiers => gpu::pci_identifiers(gpu, device, subsystem, revision, external),
        0xc33b_aeb1 NvAPI_GPU_GetGPUType => gpu::kind(gpu, to),
        0x1bb1_8724 NvAPI_GPU_GetBusType => gpu::bus_kind(gpu, to),
        0x1be0_b8e5 NvAPI_GPU_GetBusId => gpu::bus(gpu, to),
        0x2a0a_350f NvAPI_GPU_GetBusSlotId => gpu::bus_slot(gpu, to),
        0xd826_5d24 NvAPI_GPU_GetArchInfo => gpu::arch_info(gpu, to),
        0xa561_fd7d NvAPI_GPU_GetVbiosVersionString => gpu::firmware_version(gpu, to),
        0xc702_6a87 NvAPI_GPU_GetGpuCoreCount => gpu::core_count(gpu, to),
        0x7975_c581 NvAPI_GPU_GetRamBusWidth => gpu::memory_bus_width(gpu, to),
        0xd048_c3b1 NvAPI_GPU_GetCurrentPCIEDownstreamWidth => gpu::link_width(gpu, to),
        0x07f9_b368 NvAPI_GPU_GetMemoryInfo => gpu::memory_info(gpu, to),
        0xc059_9498 NvAPI_GPU_GetMemoryInfoEx => gpu::wide_memory_info(gpu, to),
        0x46fb_eb03 NvAPI_GPU_GetPhysicalFrameBufferSize => gpu::own_memory(gpu, to),
        0x5a04_b644 NvAPI_GPU_GetVirtualFrameBufferSize => gpu::all_memory(gpu, to),
        0xe364_0a56 NvAPI_GPU_GetThermalSettings => gpu::thermal_settings(gpu, index, to),
        0x60de_d2ed NvAPI_GPU_GetDynamicPstatesInfoEx => gpu::dynamic_states(gpu, to),
        0x189a_1fdf NvAPI_GPU_GetUsages => gpu::usages(gpu, to),
        0x927d_a4f6 NvAPI_GPU_GetCurrentPstate => gpu::performance_state(gpu, to),
        0x6ff8_1213 NvAPI_GPU_GetPstates20 => gpu::power_states(gpu, to),
        0xdcb6_16c3 NvAPI_GPU_GetAllClockFrequencies => gpu::clock_frequencies(gpu, to),
        0x0ff0_7fde NvAPI_GPU_GetAdapterIdFromPhysicalGpu => gpu::adapter(gpu, to),
        0x842b_066e NvAPI_GPU_GetLogicalGpuInfo => gpu::logical_info(gpu, to),

        0x9abd_d40d NvAPI_EnumNvidiaDisplayHandle => display::displays(index, to),
        0x20de_9260 NvAPI_EnumNvidiaUnAttachedDisplayHandle => display::unattached_displays(index, to),
        0x35c2_9134 NvAPI_GetAssociatedNvidiaDisplayHandle => display::display_named(name, to),
        0x22a7_8b05 NvAPI_GetAssociatedNvidiaDisplayName => display::name(display, to),
        0xd995_937e NvAPI_GetAssociatedDisplayOutputId => display::output(display, to),
        0xae45_7190 NvAPI_DISP_GetDisplayIdByDisplayName => display::id_of_name(name, to),
        0x1e9d_8a31 NvAPI_DISP_GetGDIPrimaryDisplayId => display::primary_id(to),
        0x1730_bfc9 NvAPI_GPU_GetConnectedOutputs => display::outputs(gpu, to),
        0xe3e8_9b6f NvAPI_GPU_GetActiveOutputs => display::outputs(gpu, to),
        0x0078_dba2 NvAPI_GPU_GetConnectedDisplayIds => display::connected_ids(gpu, to, count, flags),
        0x7852_10a2 NvAPI_GPU_GetAllDisplayIds => display::ids(gpu, to, count),
        0x08f2_bab4 NvAPI_SYS_GetDisplayIdFromGpuAndOutputId => display::id_of_output(gpu, output, to),
        0x112b_a1a5 NvAPI_SYS_GetGpuAndOutputIdFromDisplayId => display::gpu_and_output(id, gpu, output),
        0x9ea7_4659 NvAPI_SYS_GetPhysicalGpuFromDisplayId => display::gpu_of_id(id, to),
        0x37d3_2e69 NvAPI_GPU_GetEDID => display::edid(gpu, output, to),
        0x436c_ed76 NvAPI_DISP_GetEdidData => display::edid_of_id(id, to, kind),
        0x84f2_a8df NvAPI_Disp_GetHdrCapabilities => display::hdr_capabilities(id, to),
        0x351d_a224 NvAPI_Disp_HdrColorControl => display::hdr_color(id, to),

        0xfcea_c864 NvAPI_D3D_GetObjectHandleForResource => direct3d::resource_handle(device, resource, to),
        0x6c0e_d98c NvAPI_D3D_SetResourceHint => direct3d::accept_for_links(),
        0x9112_3d6a NvAPI_D3D_BeginResourceRendering => direct3d::accept_for_links(),
        0x37e7_191c NvAPI_D3D_EndResourceRendering => direct3d::accept_for_links(),
        0x2aed_e111 NvAPI_D3D_ImplicitSLIControl => direct3d::accept_for_links(),
        0x4b70_8b54 NvAPI_D3D_GetCurrentSLIState => direct3d::sli_state(device, to),
        0x5f68_da40 NvAPI_D3D11_IsNvShaderExtnOpCodeSupported => direct3d::has_operation(device, operation, to),
        0x3dfa_cec8 NvAPI_D3D12_IsNvShaderExtnOpCodeSupported => direct3d::has_operation(device, operation, to),
        0x9c1e_ed78 NvAPI_D3D_IsGSyncCapable => direct3d::has_variable_refresh(device, surface, to),
        0xe942_b0ff NvAPI_D3D_IsGSyncActive => direct3d::has_variable_refresh(device, surface, to),
        0x85a6_c2a0 NvAPI_D3D12_GetRaytracingCaps => direct3d::ray_capability(device, kind, to, len),
        0x01e8_7354 NvAPI_D3D12_GetGraphicsCapabilities => cores::capabilities(device, word, to),
        0x52b1_499a NvAPI_D3D1x_GetGraphicsCapabilities => cores::capabilities(device, word, to),
        0xac1c_a9e0 NvAPI_D3D_SetSleepMode => pace::set_mode(device, mode),
        0xaef9_6ca1 NvAPI_D3D_GetSleepStatus => pace::status(device, to),
        0x852c_d1d2 NvAPI_D3D_Sleep => pace::sleep(device),
        0xd998_4c05 NvAPI_D3D_SetLatencyMarker => pace::mark(device, marker),
        0x1a58_7f9c NvAPI_D3D_GetLatency => pace::reports(device, to),
        0x13c9_8f73 NvAPI_D3D12_SetAsyncFrameMarker => pace::mark_aside(queue, marker),
        0x59c2_c510 NvAPI_D3D11_SetAsyncFrameMarker => pace::mark_aside(device, marker),
        0x03d6_e8cb NvAPI_D3D12_NotifyOutOfBandCommandQueue => pace::set_aside(queue, kind),

        0xad1a_677d NvAPI_D3D12_CreateCuModule => cores::create_module(device, code, len, to),
        0x41c6_5285 NvAPI_D3D12_DestroyCuModule => cores::destroy_module(device, module),
        0xe243_6e22 NvAPI_D3D12_CreateCuFunction => cores::create_function(device, module, name, to),
        0xdf29_5ea6 NvAPI_D3D12_DestroyCuFunction => cores::destroy_function(device, function),
        0x2497_3538 NvAPI_D3D12_LaunchCuKernelChain => cores::launch_chain(list, starts, count),
        0x2a2c_79e8 NvAPI_D3D12_CreateCubinComputeShader => cores::create_shader(device, code, len, x, y, z, to),
        0x3151_211b NvAPI_D3D12_CreateCubinComputeShaderEx => cores::create_sharing_shader(device, code, len, x, y, z, shared, name, to),
        0x1dc7_261f NvAPI_D3D12_CreateCubinComputeShaderWithName => cores::create_named_shader(device, code, len, x, y, z, name, to),
        0x299f_5fdc NvAPI_D3D12_CreateCubinComputeShaderExV2 => cores::create_described_shader(request),
        0x7fb7_85ba NvAPI_D3D12_DestroyCubinComputeShader => cores::destroy_shader(device, shader),
        0x5c52_bb86 NvAPI_D3D12_LaunchCubinShader => cores::launch_shader(list, shader, x, y, z, arguments, len),
        0x8040_3fc9 NvAPI_D3D12_GetCudaTextureObject => cores::texture_number(device, image, sampler, to),
        0x48f5_b2ee NvAPI_D3D12_GetCudaSurfaceObject => cores::surface_number(device, surface, to),
        0x329f_e6e0 NvAPI_D3D12_GetCudaMergedTextureSamplerObject => cores::merged_texture(request),
        0x0dda_c234 NvAPI_D3D12_GetCudaIndependentDescriptorObject => cores::independent_descriptor(request),
        0x6e5e_a9db NvAPI_D3D12_CaptureUAVInfo => cores::capture_surface(device, to),
        0x70c0_7832 NvAPI_D3D12_IsFatbinPTXSupported => cores::takes_other_code(device, to),
        0x0ed9_8181 NvAPI_D3D11_CreateCubinComputeShader => cores::create_shader(device, code, len, x, y, z, to),
        0x32c2_a0f6 NvAPI_D3D11_CreateCubinComputeShaderEx => cores::create_sharing_shader(device, code, len, x, y, z, shared, name, to),
        0xb672_be19 NvAPI_D3D11_CreateCubinComputeShaderWithName => cores::create_named_shader(device, code, len, x, y, z, name, to),
        0xf2c7_1d48 NvAPI_D3D11_CreateCubinComputeShaderExV2 => cores::create_described_shader(request),
        0x0168_2c86 NvAPI_D3D11_DestroyCubinComputeShader => cores::destroy_shader(device, shader),
        0x427e_236d NvAPI_D3D11_LaunchCubinShader => cores::launch_in_context(context, shader, x, y, z, arguments, len, read, read_count, written, written_count),
        0x6086_bd93 NvAPI_D3D11_IsFatbinPTXSupported => cores::takes_other_code(device, to),
        0x65cb_431e NvAPI_D3D11_CreateShaderResourceView => cores::create_reading_view(device, resource, description, object, number),
        0x74a4_97a1 NvAPI_D3D11_CreateUnorderedAccessView => cores::create_changing_view(device, resource, description, object, number),
        0x89ec_a416 NvAPI_D3D11_CreateSamplerState => cores::create_sampler(device, description, object, number),
        0x9006_fa68 NvAPI_D3D11_GetCudaTextureObject => cores::texture_of(device, image, sampler, to),
        0x5d63_7d8f NvAPI_D3D11_GetCudaMergedTextureSamplerObject => cores::merged_view(request),
        0x34d2_afa8 NvAPI_D3D11_GetCudaIndependentViewObject => cores::independent_view(request),
        0x09d5_2986 NvAPI_D3D11_GetResourceHandle => direct3d::resource_handle(device, resource, to),
        0x1819_b423 NvAPI_D3D11_GetResourceGPUVirtualAddress => cores::resource_place(device, resource, to),
        0xaf6d_14da NvAPI_D3D11_GetResourceGPUVirtualAddressEx => cores::describe_place(device, to),

        0x0694_d52e NvAPI_DRS_CreateSession => profiles::create_session(to),
        0xdad9_cff8 NvAPI_DRS_DestroySession => profiles::destroy_session(session),
        0x375d_bd6b NvAPI_DRS_LoadSettings => profiles::load(session),
        0xfcbc_7e14 NvAPI_DRS_SaveSettings => profiles::save(session),
        0x5927_b094 NvAPI_DRS_RestoreAllDefaults => profiles::restore_all(session),
        0xda84_66a0 NvAPI_DRS_GetBaseProfile => profiles::base_profile(session, to),
        0x617b_ff9f NvAPI_DRS_GetCurrentGlobalProfile => profiles::base_profile(session, to),
        0xcc17_6068 NvAPI_DRS_CreateProfile => profiles::create_profile(session, profile, to),
        0x1709_3206 NvAPI_DRS_DeleteProfile => profiles::delete_profile(session, profile),
        0x61cd_6fd6 NvAPI_DRS_GetProfileInfo => profiles::profile_info(session, profile, to),
        0x7e4a_9a0b NvAPI_DRS_FindProfileByName => profiles::profile_named(session, name, to),
        0xbc37_1ee0 NvAPI_DRS_EnumProfiles => profiles::profiles(session, index, to),
        0x1dae_4fbc NvAPI_DRS_GetNumProfiles => profiles::profile_count(session, to),
        0x4347_a9de NvAPI_DRS_CreateApplication => profiles::create_application(session, profile, application),
        0x2c69_4bc6 NvAPI_DRS_DeleteApplication => profiles::delete_application(session, profile, name),
        0xed1f_8c69 NvAPI_DRS_GetApplicationInfo => profiles::application_info(session, profile, name, to),
        0x7fa2_173a NvAPI_DRS_EnumApplications => profiles::applications(session, profile, first, count, to),
        0xeee5_66b2 NvAPI_DRS_FindApplicationByName => profiles::find_application(session, name, profile, to),
        0x577d_d202 NvAPI_DRS_SetSetting => profiles::set_setting(session, profile, setting),
        0x73bf_8338 NvAPI_DRS_GetSetting => profiles::setting(session, profile, id, to),
        0xae30_39da NvAPI_DRS_EnumSettings => profiles::settings(session, profile, first, count, to),
        0xe4a2_6362 NvAPI_DRS_DeleteProfileSetting => profiles::delete_setting(session, profile, id),
        0x53f0_381e NvAPI_DRS_RestoreProfileDefaultSetting => profiles::delete_setting(session, profile, id),
        0xfa5f_6134 NvAPI_DRS_RestoreProfileDefault => profiles::restore_profile(session, profile),
        0xcb73_09cd NvAPI_DRS_GetSettingIdFromName => profiles::unknown_setting(),
        0xd61c_be6e NvAPI_DRS_GetSettingNameFromId => profiles::unknown_setting(),
    }
}

/// The functions there are, by identifier and name.
pub fn functions() -> impl Iterator<Item = (u32, &'static str)> {
    let table = table().into_iter();
    table.map(|function| (function.identifier, function.answering.name))
}

fn function_at(identifier: u32) -> u64 {
    static ADDRESSES: OnceLock<HashMap<u32, u64>> = OnceLock::new();
    let addresses = ADDRESSES.get_or_init(|| {
        let table = table();
        let functions: Vec<_> = table.iter().map(|function| function.answering).collect();
        let addresses = driver_functions(&functions).unwrap_or_else(|status| {
            tracing::error!(%status, "failed to make functions of NVAPI");
            Vec::new()
        });
        let identifiers = table.iter().map(|function| function.identifier);
        identifiers.zip(addresses).collect()
    });
    let found = addresses.get(&identifier).copied();
    if found.is_none() {
        let identifier = format_args!("{identifier:#010x}");
        tracing::debug!(identifier, "unknown function of NVAPI");
    }
    found.unwrap_or_default()
}

/// The libraries for programs of 64 and of 32 bits, unless there is no card of
/// NVIDIA they could tell of.
#[must_use]
pub fn nvapi_libraries() -> Vec<Library> {
    const NAMES: [&str; 2] = ["nvapi64.dll", "nvapi.dll"];
    if !machine::has_cards() {
        return Vec::new();
    }
    let library = |name| Library {
        name,
        exports: vec![LibraryFunction {
            name: Some("nvapi_QueryInterface"),
            ordinal: 1,
            function: DriverFunction {
                name: "nvapi_QueryInterface",
                answer: Answer::Kernel(function_at.c_entry()),
                floats: &[],
            },
        }],
        imports: Vec::new(),
        version: machine::driver_version(),
    };
    NAMES.map(library).into()
}
