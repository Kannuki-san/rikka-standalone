use std::collections::HashMap;

use rikka_nt_nvapi::functions;

#[test]
fn every_identifier_and_name_means_one_function() {
    let by_identifier: HashMap<_, _> = functions().collect();
    let by_name: HashMap<_, _> = functions().map(|(number, name)| (name, number)).collect();
    assert_eq!(by_identifier.len(), functions().count());
    assert_eq!(by_name.len(), functions().count());
}

#[test]
fn functions_games_begin_with_have_their_identifiers() {
    let by_name: HashMap<_, _> = functions().map(|(number, name)| (name, number)).collect();
    let cases = [
        ("NvAPI_Initialize", 0x0150_e828),
        ("NvAPI_Unload", 0xd22b_dd7e),
        ("NvAPI_EnumPhysicalGPUs", 0xe5ac_921f),
        ("NvAPI_GPU_GetFullName", 0xceee_8e9f),
        ("NvAPI_SYS_GetDriverAndBranchVersion", 0x2926_aaad),
        ("NvAPI_GPU_GetMemoryInfo", 0x07f9_b368),
        ("NvAPI_GPU_GetArchInfo", 0xd826_5d24),
        ("NvAPI_DRS_GetSetting", 0x73bf_8338),
        ("NvAPI_D3D_SetSleepMode", 0xac1c_a9e0),
        ("NvAPI_D3D_Sleep", 0x852c_d1d2),
        ("NvAPI_D3D_GetLatency", 0x1a58_7f9c),
    ];
    for (name, identifier) in cases {
        assert_eq!(by_name.get(name), Some(&identifier), "{name}");
    }
}
