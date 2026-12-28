use rikka_nt_nvapi::structures::{
    Application, ArchInfo, AsideMarker, ClockFrequencies, DisplayDriver, DisplayId, DriverInfo,
    DynamicStates, Edid, HdrCapabilities, HdrColor, LatencyMarker, LatencyResult, MemoryInfo,
    PowerStates, Profile, Setting, SleepMode, SleepStatus, SliState, Structure, ThermalSettings,
    Usages, WideMemoryInfo,
};

fn assert_words<T: Structure>(words: &[u32]) {
    let name = std::any::type_name::<T>();
    let known: Vec<_> = T::VERSIONS.iter().map(|version| version.word()).collect();
    assert_eq!(known, words, "{name}");
    let longest = T::VERSIONS.iter().map(|version| usize::from(version.len));
    assert_eq!(longest.max(), Some(size_of::<T>()), "{name}");
}

#[test]
fn structures_begin_with_the_words_programs_know() {
    assert_words::<MemoryInfo>(&[0x1_0014, 0x2_0018, 0x3_0020]);
    assert_words::<WideMemoryInfo>(&[0x1_0050]);
    assert_words::<DisplayDriver>(&[0x1_008c]);
    assert_words::<DriverInfo>(&[0x1_004c, 0x2_0090]);
    assert_words::<ArchInfo>(&[0x1_0010, 0x2_0010]);
    assert_words::<DisplayId>(&[0x1_0010, 0x3_0010]);
    assert_words::<DynamicStates>(&[0x1_0048]);
    assert_words::<Usages>(&[0x1_0088]);
    assert_words::<ThermalSettings>(&[0x1_0044, 0x2_0044]);
    assert_words::<ClockFrequencies>(&[0x1_0108, 0x2_0108, 0x3_0108]);
    assert_words::<PowerStates>(&[0x1_1c94, 0x2_1cf8, 0x3_1cf8]);
    assert_words::<Edid>(&[0x1_0104, 0x2_0108, 0x3_0110]);
    assert_words::<HdrCapabilities>(&[0x1_0024, 0x2_003c, 0x3_0040]);
    assert_words::<HdrColor>(&[0x1_0028, 0x2_0034]);
    assert_words::<SliState>(&[0x1_001c, 0x1_0020]);
    assert_words::<SleepStatus>(&[0x1_0088]);
    assert_words::<SleepMode>(&[0x1_002c]);
    assert_words::<LatencyMarker>(&[0x1_0058]);
    assert_words::<AsideMarker>(&[0x1_0060]);
    assert_words::<LatencyResult>(&[0x1_3c28]);
    assert_words::<Profile>(&[0x1_1014]);
    assert_words::<Application>(&[0x1_3008, 0x2_4008, 0x3_400c, 0x4_500c]);
    assert_words::<Setting>(&[0x1_3020]);
}

#[test]
fn fields_are_where_programs_read_them() {
    use std::mem::offset_of;

    let places = [
        (offset_of!(WideMemoryInfo, dedicated), 8),
        (offset_of!(SleepStatus, interval), 8),
        (offset_of!(SleepStatus, sleeps_itself), 12),
        (offset_of!(SleepMode, interval), 8),
        (offset_of!(LatencyMarker, frame), 8),
        (offset_of!(LatencyMarker, kind), 16),
        (offset_of!(AsideMarker, presented), 24),
        (offset_of!(LatencyResult, reserved), 15368),
        (offset_of!(Profile, support), 4100),
        (offset_of!(Setting, id), 4100),
        (offset_of!(Setting, predefined), 4120),
        (offset_of!(Setting, current), 8220),
    ];
    for (index, (place, wanted)) in places.into_iter().enumerate() {
        assert_eq!(place, wanted, "field {index}");
    }
}
