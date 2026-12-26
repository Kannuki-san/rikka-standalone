use rikka_nt_nvapi::DriverVersion;

#[test]
fn version_is_the_end_of_the_one_windows_shows() {
    let cases = [
        ([32, 0, 16, 2085], 62085, "620.85", "r620_85"),
        ([32, 0, 15, 6603], 56603, "566.03", "r566_03"),
        ([27, 21, 14, 5671], 45671, "456.71", "r456_71"),
    ];
    for (windows, number, text, branch) in cases {
        let version = DriverVersion::from_windows(windows);
        assert_eq!(version, DriverVersion(number));
        assert_eq!(version.to_string(), text);
        assert_eq!(version.branch(), branch);
    }
}
